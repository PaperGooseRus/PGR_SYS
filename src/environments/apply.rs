//! Планирование и запись конфигураций с точным сравнением байтов и резервными копиями.
use super::{model::{self, MAX_FILE, MAX_FILES, MAX_TOTAL}, store, templates};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet,fs::{self,OpenOptions},io::{Read,Write},path::{Path,PathBuf}};

fn err(e:impl std::fmt::Display)->String{e.to_string()}
fn link(meta:&fs::Metadata)->bool{
    if meta.file_type().is_symlink(){return true;}
    #[cfg(windows)]
    {use std::os::windows::fs::MetadataExt; if meta.file_attributes()&0x400!=0{return true;}}
    false
}
pub(crate) fn checked_root(root:&Path)->Result<PathBuf,String>{
    if !root.is_absolute(){return Err("Требуется абсолютный корень проекта.".into());}
    let meta=fs::symlink_metadata(root).map_err(err)?;
    if link(&meta)||!meta.is_dir(){return Err("Корневая папка недоступна или является ссылкой.".into());}
    fs::canonicalize(root).map_err(err)
}
/// Проверка каждого компонента под доверенным каноническим корнем.
/// Не разрешает symlink/junction/reparse point. Создаёт только промежуточные каталоги по запросу.
pub(crate) fn guard(root:&Path,rel:&Path,create_parents:bool)->Result<PathBuf,String>{
    let text=rel.to_str().ok_or("Путь не представим как текст.")?.replace('\\',"/");
    let rel=model::relative(&text)?;
    let root=checked_root(root)?;
    let mut current=root.clone();
    let components:Vec<_>=rel.components().collect();
    for (i,c) in components.iter().enumerate(){
        current.push(c.as_os_str());
        let last=i+1==components.len();
        match fs::symlink_metadata(&current){
            Ok(meta)=>{
                if link(&meta){return Err(format!("Ссылка/reparse point запрещена: {}",current.display()));}
                if !last&&!meta.is_dir(){return Err(format!("Не каталог: {}",current.display()));}
                let c=fs::canonicalize(&current).map_err(err)?;
                if !c.starts_with(&root){return Err("Путь выходит за корень.".into());}
            }
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>{
                if create_parents&&!last{
                    fs::create_dir(&current).map_err(err)?;
                    let m=fs::symlink_metadata(&current).map_err(err)?;
                    if link(&m)||!m.is_dir(){return Err("Каталог изменился при создании.".into());}
                }
            }
            Err(e)=>return Err(err(e)),
        }
    }
    Ok(current)
}
pub(crate) fn read_optional(root:&Path,rel:&Path,limit:usize)->Result<Option<String>,String>{
    let path=guard(root,rel,false)?;
    match fs::symlink_metadata(&path){
        Ok(meta)=>{
            if link(&meta)||!meta.is_file()||meta.len()>limit as u64{return Err(format!("Неподдерживаемый файл: {}",path.display()));}
            let mut bytes=Vec::new();fs::File::open(&path).map_err(err)?.take(limit as u64+1).read_to_end(&mut bytes).map_err(err)?;
            if bytes.len()>limit{return Err("Файл слишком большой.".into());}
            let text=String::from_utf8(bytes).map_err(|_|"Поддерживаются только текстовые файлы UTF-8.")?;
            if text.contains('\0'){return Err("Бинарный файл.".into());}
            Ok(Some(text))
        }
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(None),Err(e)=>Err(err(e)),
    }
}
/// Контент сравнивается целиком; fingerprint нужен лишь для журнала (не криптографический хеш).
fn fingerprint(s:&str)->String{
    let mut x=0xcbf29ce484222325u64;
    for b in s.as_bytes(){x^=*b as u64;x=x.wrapping_mul(0x100000001b3);}
    format!("{x:016x}")
}
/// Запись во временный файл в той же директории. Для нового файла hard_link
/// не перезаписывает появившуюся цель; для существующего файла повторно сверяем исходные байты.
pub(crate) fn write_checked(root:&Path,rel:&Path,before:Option<&str>,after:&str,limit:usize)->Result<(),String>{
    if after.len()>limit{return Err("Превышен размер файла.".into());}
    let target=guard(root,rel,true)?;
    if read_optional(root,rel,limit)?.as_deref()!=before{return Err(format!("Файл изменился после предпросмотра: {}",rel.display()));}
    let parent=target.parent().ok_or("Нет родительской папки.")?;
    let temp=parent.join(format!(".{}.tmp",model::unique_id()));
    let outcome=(||{
        let mut f=OpenOptions::new().write(true).create_new(true).open(&temp).map_err(err)?;
        f.write_all(after.as_bytes()).map_err(err)?;f.sync_all().map_err(err)?;drop(f);
        let current=guard(root,rel,false)?;
        if current!=target||read_optional(root,rel,limit)?.as_deref()!=before{return Err("Цель изменилась во время записи.".into());}
        if before.is_none(){fs::hard_link(&temp,&target).map_err(err)?;}
        else{fs::rename(&temp,&target).map_err(err)?;}
        Ok(())
    })();
    let _=fs::remove_file(&temp);
    outcome
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Choice {Skip,Write,Alternate}
#[derive(Clone)]
pub(crate) struct Row{
    pub path:String,pub before:Option<String>,pub proposed:String,pub error:Option<String>,pub review:bool,pub choice:Choice,
}
impl Row{
    pub fn status(&self)->(&'static str,bool){
        if self.error.is_some(){("Ошибка",false)}
        else if self.before.as_deref()==Some(self.proposed.as_str()){("Совпадает",true)}
        else if self.before.is_some(){("Конфликт",false)}
        else if self.review{("Требуется решение",false)}
        else{("Создать",true)}
    }
}
#[derive(Clone)]
pub(crate) struct Plan {
    pub root:PathBuf,pub requested_root:PathBuf,pub profile:String,pub profile_index:usize,pub template_name:String,
    pub template_id:String,pub revision:u32,pub rows:Vec<Row>,pub warnings:Vec<String>,
}
impl Plan{
    pub fn counts(&self)->(usize,usize,usize){
        let(mut create,mut same,mut conflict)=(0,0,0);
        for r in &self.rows{if r.error.is_some()||r.review||r.before.is_some()&&r.before.as_deref()!=Some(r.proposed.as_str()){conflict+=1;}else if r.before.is_none(){create+=1;}else{same+=1;}}
        (create,same,conflict)
    }
}
pub(crate) fn prepare(root:PathBuf,profile:String,profile_index:usize,template:model::Template,project_name:String)->Result<Plan,String>{
    let real=checked_root(&root)?;
    let files=templates::generate(&template,&project_name)?;
    let cmake_missing=template.build.enabled&&!real.join("CMakeLists.txt").is_file();
    let embedded_unconfigured=template.category=="Embedded"&&template.build.enabled&&template.build.toolchain.is_empty();
    let toolchain_missing=template.build.enabled&&!template.build.toolchain.is_empty()&&
        guard(&real,&model::relative(&template.build.toolchain)?,false).map(|p|!p.is_file()).unwrap_or(true);
    let other_ci=if template.ci.provider!=model::CiProvider::None{
        let gitlab=real.join(".gitlab-ci.yml").exists();
        let github=guard(&real,Path::new(".github/workflows"),false).ok()
            .and_then(|p|fs::read_dir(p).ok()).is_some_and(|entries|entries.filter_map(Result::ok).any(|e|{
                let name=e.file_name().to_string_lossy().into_owned();
                (name.ends_with(".yml")||name.ends_with(".yaml"))&&name!="dev-workspace-ci.yml"
            }));
        match template.ci.provider{model::CiProvider::Github=>gitlab||github,model::CiProvider::Gitlab=>github||real.join(".github/workflows/dev-workspace-ci.yml").exists(),_=>false}
    }else{false};
    let mut warnings=Vec::new();
    if cmake_missing{warnings.push("CMakeLists.txt не найден. Presets/CI считаются заготовками и требуют явного выбора.".into());}
    if embedded_unconfigured||toolchain_missing{warnings.push("Проверьте toolchain для целевой платформы; конфигурация сборки не готова к запуску.".into());}
    if other_ci{warnings.push("Найдена другая конфигурация CI. Не создаём конкурирующий пайплайн автоматически.".into());}
    if template.ci.provider!=model::CiProvider::None{warnings.push("CI: проверьте runner, SDK, зависимости и YAML; публикация не выполняется.".into());}
    let mut rows=Vec::new();let mut input_bytes=0;
    for(path,proposed)in files{
        let review=(path=="CMakePresets.json"||path.starts_with(".github/workflows/")||path==".gitlab-ci.yml")&&(cmake_missing||embedded_unconfigured||toolchain_missing)
            ||(path.starts_with(".github/workflows/")||path==".gitlab-ci.yml")&&other_ci;
        match read_optional(&real,&model::file_path(&path)?,MAX_FILE){
            Ok(before)=>{
                input_bytes+=before.as_ref().map(String::len).unwrap_or(0);
                if input_bytes>MAX_TOTAL{return Err("Слишком много существующих данных для предпросмотра.".into());}
                let choice=if before.is_none()&&!review{Choice::Write}else{Choice::Skip};
                rows.push(Row{path,before,proposed,error:None,review,choice});
            }
            Err(error)=>rows.push(Row{path,before:None,proposed,error:Some(error),review,choice:Choice::Skip}),
        }
    }
    Ok(Plan{root:real,requested_root:root,profile,profile_index,template_name:template.name,template_id:template.id,revision:template.revision,rows,warnings})
}

#[derive(Clone,Default,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub(crate) struct Change{pub path:String,pub before:Option<String>,pub after:String,pub before_hash:String,pub after_hash:String}
#[derive(Clone,Default,PartialEq,Serialize,Deserialize)]
#[serde(default)]
struct Backup{
    schema:u32,id:String,root:PathBuf,profile:String,template:String,revision:u32,time:u64,changes:Vec<Change>,
}
#[derive(Clone,Default,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub(crate) struct History {
    pub id:String,pub root:PathBuf,pub profile:String,pub template:String,pub revision:u32,pub time:u64,
    pub result:String,pub paths:Vec<String>,pub backup:PathBuf,pub reverted:bool,
}

fn alternate(path:&str)->String{format!("{path}.dw-proposed.txt")}
fn backup_dir()->Result<PathBuf,String>{
    let base=if cfg!(windows){std::env::var_os("LOCALAPPDATA").map(PathBuf::from)}else{
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(||std::env::var_os("HOME").map(|p|PathBuf::from(p).join(".local/share")))
    }.filter(|p|p.is_absolute()).ok_or("Не найдена локальная папка данных.")?;
    let base=checked_root(&base).or_else(|_|{fs::create_dir_all(&base).map_err(err)?;checked_root(&base)})?;
    let path=guard(&base,Path::new("DevWorkspace/environment-backups/manifest.ron"),true)?;
    checked_root(path.parent().ok_or("Нет папки резервных копий.")?)
}
fn backup_manifest(b:&Backup)->Result<PathBuf,String>{
    let root=backup_dir()?;
    let path=guard(&root,Path::new(&b.id),false)?;
    fs::create_dir(&path).map_err(err)?;
    let text=store::encode(b)?;
    write_checked(&path,Path::new("manifest.ron"),None,&text,MAX_TOTAL*8)?;
    Ok(path.join("manifest.ron"))
}
fn undo_change(root:&Path,c:&Change)->Result<(),String>{
    let rel=model::file_path(&c.path)?;
    let current=read_optional(root,&rel,MAX_FILE)?;
    if current==c.before{return Ok(());}
    if current.as_deref()!=Some(c.after.as_str()){return Err(format!("После применения файл изменён: {}",c.path));}
    if let Some(before)=&c.before{write_checked(root,&rel,Some(c.after.as_str()),before,MAX_FILE)}
    else{
        let path=guard(root,&rel,false)?;
        if read_optional(root,&rel,MAX_FILE)?.as_deref()!=Some(c.after.as_str()){return Err("Файл изменился перед удалением.".into());}
        fs::remove_file(path).map_err(err)
    }
}

pub(crate) fn apply(plan:Plan)->Result<History,String>{
    if checked_root(&plan.requested_root)?!=plan.root{return Err("Корень проекта изменился; обновите план.".into());}
    let mut changes=Vec::new();let mut names=BTreeSet::new();let mut size=0;
    for row in plan.rows{
        if row.choice==Choice::Skip||row.before.as_deref()==Some(row.proposed.as_str()){continue;}
        if row.error.is_some(){return Err(format!("Недоступный ресурс: {}",row.path));}
        let(path,before)=if row.choice==Choice::Alternate{(alternate(&row.path),None)}else{(row.path,row.before)};
        let rel=model::file_path(&path)?;
        if !names.insert(path.to_ascii_lowercase()){return Err("Повтор целевого файла.".into());}
        if read_optional(&plan.root,&rel,MAX_FILE)?!=before{return Err(format!("Изменился файл: {path}. Пересчитайте план."));}
        size+=row.proposed.len()+before.as_ref().map(String::len).unwrap_or(0);
        if row.proposed.len()>MAX_FILE||row.proposed.contains('\0')||size>MAX_TOTAL*2{return Err("Слишком много данных.".into());}
        changes.push(Change{path,before_hash:before.as_deref().map(fingerprint).unwrap_or_default(),after_hash:fingerprint(&row.proposed),before,after:row.proposed});
    }
    let mut history=History{id:model::unique_id(),root:plan.root,profile:plan.profile,template:plan.template_name,revision:plan.revision,time:model::now(),..Default::default()};
    if changes.is_empty(){history.result="Нет записей: совпадают или оставлены без изменений.".into();return Ok(history);}
    let backup=Backup{schema:1,id:history.id.clone(),root:history.root.clone(),profile:history.profile.clone(),template:history.template.clone(),revision:history.revision,time:history.time,changes};
    history.backup=backup_manifest(&backup)?;
    let mut completed=Vec::new();
    for c in &backup.changes{
        let rel=model::file_path(&c.path)?;
        match write_checked(&history.root,&rel,c.before.as_deref(),&c.after,MAX_FILE){
            Ok(())=>{completed.push(c);history.paths.push(c.path.clone());}
            Err(e)=>{
                let mut errors=Vec::new();
                for prior in completed.iter().rev(){if let Err(e)=undo_change(&history.root,prior){errors.push(e);}}
                history.result=if errors.is_empty(){format!("Ошибка применения: {e}. Выполненные изменения возвращены.")}else{format!("Частичное применение: {e}\nОшибки отката: {}",errors.join("\n"))};
                return Ok(history);
            }
        }
    }
    history.result=format!("Записано файлов: {}. Сохранена резервная копия.",history.paths.len());
    Ok(history)
}

pub(crate) fn restore(record:History,current_root:PathBuf)->Result<History,String>{
    let mut record=record;
    let root=checked_root(&current_root)?;
    if root!=record.root{return Err("Выберите проект, для которого создана копия.".into());}
    if record.backup.as_os_str().is_empty(){return Err("Нет резервной копии.".into());}
    let local=backup_dir()?;
    let manifest=guard(&local,&model::relative(&format!("{}/manifest.ron",record.id))?,false)?;
    if record.backup!=manifest{return Err("Путь резервной копии не совпадает с локальным журналом.".into());}
    let s=read_optional(&local,&model::relative(&format!("{}/manifest.ron",record.id))?,MAX_TOTAL*8)?.ok_or("Копия недоступна.")?;
    let b:Backup=store::decode(&s)?;
    if b.schema!=1||b.id!=record.id||b.root!=root||b.changes.len()>MAX_FILES{return Err("Некорректная резервная копия.".into());}
    let mut errors=Vec::new();let mut restored=0;
    for c in b.changes.iter().rev(){
        if c.after.len()>MAX_FILE||c.before.as_ref().is_some_and(|s|s.len()>MAX_FILE)||fingerprint(&c.after)!=c.after_hash||c.before.as_deref().map(fingerprint).unwrap_or_default()!=c.before_hash{
            errors.push(format!("Нарушена целостность: {}",c.path));continue;
        }
        match undo_change(&root,c){Ok(())=>restored+=1,Err(e)=>errors.push(e)}
    }
    record.reverted=errors.is_empty();
    record.result=format!("Восстановление: {restored}/{}\n{}",b.changes.len(),errors.join("\n"));
    Ok(record)
}

/// Восстановление списка резервных копий после неожиданного закрытия.
pub(crate) fn recover()->Vec<History>{
    let Ok(root)=backup_dir()else{return vec![];};
    let Ok(entries)=fs::read_dir(&root)else{return vec![];};
    entries.filter_map(Result::ok).take(200).filter_map(|e|{
        let id=e.file_name().to_str()?.to_owned();
        let rel=model::relative(&format!("{id}/manifest.ron")).ok()?;
        let content=read_optional(&root,&rel,MAX_TOTAL*8).ok()??;
        let b:Backup=store::decode(&content).ok()?;
        if b.schema!=1||b.id!=id||b.changes.len()>MAX_FILES{return None;}
        Some(History{id,root:b.root,profile:b.profile,template:b.template,revision:b.revision,time:b.time,
            result:"Обнаружена резервная копия. Состояние применения необходимо проверить.".into(),paths:b.changes.into_iter().map(|c|c.path).collect(),backup:root.join(rel),reverted:false})
    }).collect()
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn stale_bytes_are_not_replaced(){
        let root=std::env::temp_dir().join(model::unique_id());fs::create_dir(&root).unwrap();let p=Path::new(".clang-format");
        fs::write(root.join(p),"newer").unwrap();
        assert!(write_checked(&root,p,Some("old"),"new",MAX_FILE).is_err());
        assert_eq!(fs::read_to_string(root.join(p)).unwrap(),"newer");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]fn read_conflict_leaves_original(){
        let root=std::env::temp_dir().join(model::unique_id());fs::create_dir(&root).unwrap();
        fs::write(root.join(".clang-format"),"# user").unwrap();
        let mut t=model::Template::new("T");t.quality.format=true;
        let plan=prepare(root.clone(),"dev".into(),0,t,"P".into()).unwrap();
        assert_eq!(plan.rows[0].choice,Choice::Skip);assert_eq!(fs::read_to_string(root.join(".clang-format")).unwrap(),"# user");
        fs::remove_dir_all(root).unwrap();
    }
}
