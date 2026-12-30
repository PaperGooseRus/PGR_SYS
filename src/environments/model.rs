//! Переносимая модель шаблона и локальная привязка к существующему Profile.
use crate::{path::PathEntry, workspace::{Profile, Task}};
use serde::{Deserialize, Serialize};
use std::{collections::{BTreeMap, BTreeSet}, path::{Component, PathBuf}, sync::atomic::{AtomicU64, Ordering}, time::{SystemTime, UNIX_EPOCH}};

pub(crate) const MAX_FILE: usize = 128 * 1024;
pub(crate) const MAX_TOTAL: usize = 768 * 1024;
pub(crate) const MAX_FILES: usize = 48;
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(crate) fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() }
pub(crate) fn unique_id() -> String {
    format!("dw-{}-{}-{}", SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos(),
        std::process::id(), SEQUENCE.fetch_add(1, Ordering::Relaxed))
}

/// Только нормальные относительные компоненты, на обеих платформах.
/// Windows ADS, устройства, неоднозначные имена и обход через '..' запрещены.
pub(crate) fn relative(value: &str) -> Result<PathBuf, String> {
    let text=value.trim();
    if text.is_empty() || text.starts_with('/') || text.starts_with('\\') ||
        text.contains([':', '\\', '\0', '<', '>', '"', '|', '?', '*']) ||
        text.chars().any(char::is_control) {
        return Err(format!("Недопустимый относительный путь: {value}"));
    }
    let mut result=PathBuf::new();
    for part in text.split('/') {
        if part.is_empty() || part=="." || part==".." || part.ends_with(['.', ' ']) {
            return Err(format!("Недопустимый компонент пути: {part}"));
        }
        let upper=part.split('.').next().unwrap_or("").to_ascii_uppercase();
        if ["CON","PRN","AUX","NUL","COM1","COM2","COM3","COM4","COM5","COM6","COM7","COM8","COM9",
            "LPT1","LPT2","LPT3","LPT4","LPT5","LPT6","LPT7","LPT8","LPT9"].contains(&upper.as_str()) ||
            matches!(part.to_ascii_lowercase().as_str(),".git"|".ssh"|".dev-workspace-backups") {
            return Err(format!("Запрещённый компонент пути: {part}"));
        }
        result.push(part);
    }
    if result.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err("Требуется относительный путь.".into());
    }
    Ok(result)
}
pub(crate) fn file_path(value: &str) -> Result<PathBuf, String> {
    let path=relative(value)?;
    for c in path.components() {
        let s=c.as_os_str().to_string_lossy().to_ascii_lowercase();
        if matches!(s.as_str(),".venv"|"venv"|"build"|"target"|"node_modules"|".env"|".env.local"|".npmrc"|".pypirc"|".netrc") {
            return Err(format!("Не переносим локальный ресурс: {value}"));
        }
    }
    let name=path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    let ext=path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    if !matches!(name.as_str(),".clang-format" | ".clang-tidy" | "doxyfile" | ".editorconfig" | ".gitignore")
        && !matches!(ext.as_str(),"json"|"jsonc"|"yaml"|"yml"|"toml"|"txt"|"md"|"ini"|"cfg"|"conf"|"lock"|"code-profile") {
        return Err(format!("Файл не является поддерживаемой текстовой конфигурацией: {value}"));
    }
    Ok(path)
}
pub(crate) fn portable_path(s: &str)->String { s.trim().replace('\\', "/") }

fn identifier(s: &str)->bool {
    !s.is_empty() && s.len()<=160 && !s.starts_with('-')
        && s.chars().all(|c|c.is_ascii_alphanumeric()||"-_.+".contains(c))
}
pub(crate) fn version(s:&str)->bool {
    s=="*" || (!s.is_empty() && s.len()<=80 && !s.starts_with('-')
        && s.chars().all(|c|c.is_ascii_alphanumeric()||".-_+".contains(c)))
}
pub(crate) fn version_matches(output:&str, required:&str)->bool {
    if required=="*" || required.is_empty(){return true;}
    let Ok(_) = required.trim_end_matches(".x").split('.').map(str::parse::<u64>).collect::<Result<Vec<_>,_>>() else {
        return output.split_whitespace().any(|t|t==required);
    };
    output.split(|c:char|!c.is_ascii_digit()&&c!='.').filter(|s|!s.is_empty()).any(|s| {
        if let Some(prefix)=required.strip_suffix(".x") {
            s.starts_with(&format!("{prefix}."))
        }else {s==required}
    })
}
pub(crate) fn secret_name(s:&str)->bool{
    let n=s.to_ascii_uppercase();
    ["TOKEN","PASSWORD","SECRET","PRIVATE_KEY","API_KEY","CREDENTIAL","ACCESS_KEY"].iter().any(|k|n.contains(*k))
}
pub(crate) fn parse_vars(s:&str)->Result<BTreeMap<String,String>,String>{
    let mut out=BTreeMap::new();
    for line in s.lines().filter(|l|!l.trim().is_empty()){
        let (k,v)=line.split_once('=').ok_or("Переменные: ИМЯ=значение.")?;
        let k=k.trim();let mut chars=k.chars();
        if !matches!(chars.next(),Some(c) if c.is_ascii_alphabetic()||c=='_')||!chars.all(|c|c.is_ascii_alphanumeric()||c=='_')
            ||["PATH","VIRTUAL_ENV","PYTHONHOME"].iter().any(|r|k.eq_ignore_ascii_case(r))||v.contains('\0') {
            return Err(format!("Недопустимая переменная: {k}"));
        }
        if secret_name(k) {return Err(format!("Не сохраняйте секрет в шаблоне: {k}"));}
        if v.contains('\\') || v.contains(":/") || v.starts_with('/') {return Err(format!("Машинный путь в переменной: {k}. Настройте его в профиле."));}
        if out.insert(k.to_owned(),v.to_owned()).is_some(){return Err(format!("Повтор переменной: {k}"));}
    }
    Ok(out)
}

#[derive(Clone,Copy,Default,Debug,PartialEq,Eq,Serialize,Deserialize)]
pub(crate) enum PythonManager {#[default] Venv,Uv}
#[derive(Clone,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub(crate) struct PythonSpec {
    pub enabled:bool,pub manager:PythonManager,pub version:String,pub path:String,
    pub requirements_path:String,pub requirements_text:String,
}
impl Default for PythonSpec{fn default()->Self{Self{
    enabled:false,manager:PythonManager::Venv,version:"*".into(),path:".venv".into(),
    requirements_path:"requirements-dev.txt".into(),requirements_text:"# Добавьте зависимости с проверенными версиями.\n".into()
}}}

#[derive(Clone,Default,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub(crate) struct Extension {pub id:String,pub version:String,pub required:bool}
#[derive(Clone,Copy,Default,Debug,PartialEq,Eq,Serialize,Deserialize)]
pub(crate) enum LanguageServer {#[default] None,CppTools,Clangd}
#[derive(Clone,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub(crate) struct VsSpec {
    pub enabled:bool,pub profile_name:String,pub profile_source:String,pub extensions:Vec<Extension>,
    pub format_on_save:bool,pub server:LanguageServer,pub include_paths:String,
}
impl Default for VsSpec{fn default()->Self{Self{enabled:false,profile_name:String::new(),profile_source:String::new(),extensions:vec![],
    format_on_save:false,server:LanguageServer::None,include_paths:String::new()}}}
#[derive(Clone,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub(crate) struct Quality {
    pub format:bool,pub style:String,pub indent:u32,pub column:u32,pub braces:String,
    pub tidy:bool,pub checks:String,pub header_filter:String,
    pub docs:bool,pub doc_name:String,pub doc_inputs:String,pub doc_output:String,pub dot:bool,
    pub editorconfig:bool,pub gitignore:bool,
}
impl Default for Quality{fn default()->Self{Self{format:false,style:"LLVM".into(),indent:4,column:100,braces:"Attach".into(),
    tidy:false,checks:"-*,bugprone-*,performance-*".into(),header_filter:".*".into(),
    docs:false,doc_name:String::new(),doc_inputs:"src\ninclude".into(),doc_output:"docs".into(),dot:false,editorconfig:false,gitignore:false}}}
#[derive(Clone,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub(crate) struct Build {pub enabled:bool,pub generator:String,pub dir:String,pub toolchain:String,pub standard:String,pub tests:bool}
impl Default for Build {fn default()->Self{Self{enabled:false,generator:"Ninja".into(),dir:"build".into(),toolchain:String::new(),standard:"17".into(),tests:true}}}
#[derive(Clone,Copy,Default,Debug,PartialEq,Eq,Serialize,Deserialize)]
pub(crate) enum CiProvider {#[default] None,Github,Gitlab}
#[derive(Clone,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub(crate) struct Ci {
    pub provider:CiProvider,pub name:String,pub runner:String,pub branch:String,pub checkout_ref:String,
    pub tests:bool,pub format:bool,pub tidy:bool,pub docs:bool,
}
impl Default for Ci{fn default()->Self{Self{provider:CiProvider::None,name:"Dev Workspace CI".into(),runner:"ubuntu-latest".into(),branch:"main".into(),
    checkout_ref:"v4".into(),tests:true,format:false,tidy:false,docs:false}}}

#[derive(Clone,Default,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub(crate) struct Template {
    pub id:String,pub revision:u32,pub name:String,pub category:String,pub description:String,
    pub requirements:BTreeMap<String,String>,pub paths:Vec<PathEntry>,pub isolated:bool,pub variables:String,pub tasks:Vec<Task>,
    pub python:PythonSpec,pub vscode:VsSpec,pub quality:Quality,pub build:Build,pub ci:Ci,
    pub files:BTreeMap<String,String>,pub disabled:BTreeSet<String>,
}
impl Template {
    pub fn new(name:&str)->Self{Self{id:unique_id(),revision:1,name:name.into(),category:"Пользовательские".into(),..Default::default()}}
    pub fn requirements(&self)->BTreeMap<String,String>{
        let mut r=self.requirements.clone();
        let mut add=|command:&str|{r.entry(command.into()).or_insert("*".into());};
        if self.python.enabled{add("python");if self.python.manager==PythonManager::Uv{add("uv");}}
        if self.vscode.enabled{add("code");if self.vscode.server==LanguageServer::Clangd{add("clangd");}}
        if self.quality.format{add("clang-format");}if self.quality.tidy{add("clang-tidy");}
        if self.quality.docs{add("doxygen");if self.quality.dot{add("dot");}}
        if self.build.enabled{add("cmake");if self.build.generator=="Ninja"{add("ninja");}if self.build.tests{add("ctest");}}
        if self.ci.provider!=CiProvider::None{add("git");}
        if self.python.enabled && self.python.version!="*" {
            r.insert("python".into(),self.python.version.clone());
        }
        r
    }
    pub fn validate(&self)->Result<(),String>{
        if !identifier(&self.id)||self.revision==0||self.name.trim().is_empty()||self.name.len()>200{return Err("Проверьте ID, название и ревизию.".into());}
        if self.description.len()>4096||self.category.len()>100||self.requirements.len()>120||self.paths.len()>80||self.tasks.len()>80{return Err("Слишком большой шаблон.".into());}
        for (k,v) in &self.requirements{if !identifier(k)||!version(v){return Err(format!("Некорректное требование: {k}={v}"));}}
        for p in &self.paths{relative(&p.directory)?;}
        parse_vars(&self.variables)?;
        for task in &self.tasks{
            if !identifier(&task.program)||task.args.len()>4096||task.name.len()>200||task.args.contains('\0')
                ||!task.variables.is_empty()||(!task.workdir.is_empty()&&relative(&task.workdir).is_err())||task.args.lines().any(|a|a.contains('\\')||a.contains(":/")||a.starts_with('/')) {
                return Err(format!("Непереносимая задача: {}",task.name));
            }
        }
        if self.python.enabled{relative(&self.python.path)?;file_path(&self.python.requirements_path)?;
            if !version(&self.python.version){return Err("Некорректная версия Python.".into());}}
        if self.vscode.enabled{
            if self.vscode.profile_name.len()>120||self.vscode.profile_name.chars().any(char::is_control)||self.vscode.extensions.len()>100{return Err("Проверьте имя профиля и расширения.".into());}
            for e in &self.vscode.extensions{if !identifier(&e.id)||!e.id.contains('.')||(!e.version.is_empty()&&!version(&e.version)){return Err(format!("Некорректное расширение: {}",e.id));}}
            for line in self.vscode.include_paths.lines().filter(|s|!s.trim().is_empty()){relative(line)?;}
        }
        if self.quality.format && (!(1..=16).contains(&self.quality.indent)||self.quality.column>300){return Err("Проверьте отступ и ColumnLimit.".into());}
        if self.quality.docs{
            relative(&self.quality.doc_output)?;
            for line in self.quality.doc_inputs.lines().filter(|s|!s.trim().is_empty()){relative(line)?;}
        }
        if self.build.enabled{
            relative(&self.build.dir)?;
            if !self.build.toolchain.is_empty(){relative(&self.build.toolchain)?;}
            if !matches!(self.build.generator.as_str(),"Ninja"|"Unix Makefiles"|"MinGW Makefiles"){return Err("Выберите поддерживаемый генератор.".into());}
            if !["11","14","17","20","23"].contains(&self.build.standard.as_str()){return Err("Проверьте стандарт C++.".into());}
        }
        if self.ci.provider!=CiProvider::None{
            if self.ci.name.is_empty()||self.ci.name.len()>100||self.ci.name.chars().any(char::is_control)||self.ci.runner.len()>80||self.ci.branch.len()>100||
                !identifier(&self.ci.runner)||!self.ci.branch.chars().all(|c|c.is_ascii_alphanumeric()||"-_./".contains(c))||
                !identifier(&self.ci.checkout_ref) {return Err("Проверьте параметры CI.".into());}
        }
        if self.files.len()>MAX_FILES||self.disabled.len()>MAX_FILES{return Err("Слишком много ресурсов.".into());}
        let mut bytes=self.python.requirements_text.len()+self.vscode.profile_source.len();
        for (p,text) in &self.files {file_path(p)?;if text.len()>MAX_FILE||text.contains('\0'){return Err(format!("Некорректный размер или формат: {p}"));}bytes+=text.len();}
        for p in &self.disabled{file_path(p)?;}
        if self.python.requirements_text.len()>MAX_FILE||self.vscode.profile_source.len()>MAX_FILE||bytes>MAX_TOTAL{return Err("Превышен размер ресурсов.".into());}
        Ok(())
    }
}

#[derive(Clone,Default,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub(crate) struct Binding {
    /// Снимок конкретной ревизии, поэтому удаление/изменение библиотеки не меняет проект.
    pub snapshot:Option<Template>,
    pub python_exe:String,pub uv_exe:String,pub venv_target:String,pub requirements_path:String,
    pub manager:PythonManager,pub python_version:String,
    pub vscode_cli:String,pub vscode_profile:String,pub vscode_confirmed:bool,
    pub build_dir:String,pub toolchain_file:String,pub generator:String,
}

impl Binding {
    pub fn attach(profile:&mut Profile, template:&Template, use_path_flag:bool)->Result<Vec<String>,String>{
        template.validate()?;
        let mut report=Vec::new();
        for (k,v) in template.requirements(){if let Some(existing)=profile.requirements.get(&k){if existing!=&v{report.push(format!("{k}: сохранено локальное требование {existing} вместо {v}"));}}
            else{profile.requirements.insert(k,v);}}
        for path in &template.paths{if !profile.paths.iter().any(|p|p.directory.eq_ignore_ascii_case(&path.directory)){profile.paths.push(path.clone());}}
        if use_path_flag{profile.isolated_path=template.isolated;}
        // Существующие строки, включая комментарии и локальные секреты, оставляем как есть.
        for(k,v)in parse_vars(&template.variables)? {
            if !profile.variables.lines().filter_map(|l|l.split_once('=')).any(|(n,_)|n.trim().eq_ignore_ascii_case(&k)){
                if !profile.variables.is_empty()&&!profile.variables.ends_with('\n'){profile.variables.push('\n');}
                profile.variables.push_str(&format!("{k}={v}\n"));
            }else{report.push(format!("{k}: сохранена локальная переменная"));}
        }
        for task in &template.tasks{if !profile.tasks.iter().any(|t|t.name==task.name){let mut copy=task.clone();copy.id=unique_id();copy.provenance=format!("{} · r{}",template.id,template.revision);profile.tasks.push(copy);}}
        let b=&mut profile.environment;
        let was_empty=b.snapshot.is_none() && b.python_exe.is_empty() && b.uv_exe.is_empty() && b.venv_target.is_empty();
        if b.venv_target.is_empty(){b.venv_target=template.python.path.clone();}
        if b.requirements_path.is_empty(){b.requirements_path=template.python.requirements_path.clone();}
        if b.python_version.is_empty(){b.python_version=template.python.version.clone();}
        if was_empty{b.manager=template.python.manager;}
        if b.vscode_profile.is_empty(){b.vscode_profile=template.vscode.profile_name.clone();b.vscode_confirmed=false;}
        if b.build_dir.is_empty(){b.build_dir=template.build.dir.clone();}
        if b.generator.is_empty(){b.generator=template.build.generator.clone();}
        if b.toolchain_file.is_empty(){b.toolchain_file=template.build.toolchain.clone();}
        b.snapshot=Some(template.clone());
        report.push("Привязка и требования в черновике. Существующие PATH, пины, venv, задачи и локальные пути сохранены. Примените профиль.".into());
        Ok(report)
    }
    /// Локальная версия для генерации. Путь к SDK вне проекта не переносится в общие файлы.
    pub fn effective(&self,template:&Template)->Template{
        let mut t=template.clone();
        if !self.venv_target.is_empty()&&relative(&self.venv_target).is_ok(){t.python.path=self.venv_target.clone();}
        if !self.requirements_path.is_empty()&&file_path(&self.requirements_path).is_ok(){t.python.requirements_path=self.requirements_path.clone();}
        if !self.python_version.is_empty(){t.python.version=self.python_version.clone();}
        t.python.manager=self.manager;
        if !self.vscode_profile.is_empty(){t.vscode.profile_name=self.vscode_profile.clone();}
        if !self.build_dir.is_empty(){t.build.dir=self.build_dir.clone();}
        if !self.generator.is_empty(){t.build.generator=self.generator.clone();}
        if !self.toolchain_file.is_empty()&&relative(&self.toolchain_file).is_ok(){t.build.toolchain=self.toolchain_file.clone();}
        t
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn bad_paths(){for p in ["../x.txt","C:/x.txt","a\\b.txt",".git/config","a/NUL.txt","a//b.txt",".venv/x.txt"]{assert!(file_path(p).is_err(),"{p}");}assert!(file_path(".vscode/settings.json").is_ok());}
    #[test]fn independent_bindings(){
        let mut t=Template::new("embedded");t.requirements.insert("gcc".into(),"15.2.0".into());
        let mut a=Profile::default();let mut b=Profile::default();a.venv="already".into();
        Binding::attach(&mut a,&t,false).unwrap();Binding::attach(&mut b,&t,false).unwrap();
        t.revision=2;assert_eq!(a.environment.snapshot.as_ref().unwrap().revision,1);assert_eq!(a.venv,"already");assert!(b.venv.is_empty());
    }
}
