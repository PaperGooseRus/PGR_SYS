//! Хранилище библиотеки и переносимый RON-манифест через существующее API eframe.
use super::{apply,model::{self,Template,MAX_FILE,MAX_TOTAL},templates};
use serde::{Serialize,Deserialize,de::DeserializeOwned};
use std::{fs,path::{Path,PathBuf},collections::BTreeMap};

pub(crate) const KEY:&str="environment_templates_v1";
#[derive(Clone,Default,Serialize,Deserialize)]
#[serde(default)]
pub(crate) struct Library{pub templates:Vec<Template>,pub history:Vec<apply::History>}

#[derive(Default)]
struct Memory(BTreeMap<String,String>);
impl eframe::Storage for Memory{
    fn get_string(&self,key:&str)->Option<String>{self.0.get(key).cloned()}
    fn set_string(&mut self,key:&str,value:String){self.0.insert(key.into(),value);}
    fn flush(&mut self){}
}
pub(crate) fn encode<T:Serialize>(v:&T)->Result<String,String>{
    let mut store=Memory::default();eframe::set_value(&mut store,"value",v);
    store.0.remove("value").ok_or("Не удалось сериализовать RON.".into())
}
pub(crate) fn decode<T:DeserializeOwned>(s:&str)->Result<T,String>{
    let mut store=Memory::default();store.0.insert("value".into(),s.into());
    eframe::get_value(&store,"value").ok_or("Неизвестный или повреждённый формат RON.".into())
}

#[derive(Serialize,Deserialize)]
struct Manifest{schema:u32,template:Template}

pub(crate) fn export(directory:&Path,t:&Template)->Result<String,String>{
    t.validate()?;
    if !directory.is_absolute()||directory.exists(){return Err("Укажите новый абсолютный каталог экспорта.".into());}
    let parent=directory.parent().ok_or("Не найден родительский каталог.")?;
    let parent=apply::checked_root(parent)?;
    let name=directory.file_name().and_then(|s|s.to_str()).ok_or("Некорректное имя каталога.")?;
    let root=apply::guard(&parent,&model::relative(name)?,false)?;
    fs::create_dir(&root).map_err(|e|e.to_string())?;
    let manifest=encode(&Manifest{schema:1,template:t.clone()})?;
    let files=templates::generate(t,&t.name)?;
    for(p,text)in files{let rel=PathBuf::from("files").join(model::file_path(&p)?);apply::write_checked(&root,&rel,None,&text,MAX_FILE)?;}
    if t.vscode.enabled&&!t.vscode.profile_source.is_empty(){
        apply::write_checked(&root,Path::new("vscode/Embedded.code-profile"),None,&t.vscode.profile_source,MAX_FILE)?;
    }
    // Манифест записывается последним: неполный экспорт не считается действительным.
    apply::write_checked(&root,Path::new("manifest.ron"),None,&manifest,MAX_TOTAL*4)?;
    Ok(format!("Экспортировано: {}",root.display()))
}
pub(crate) fn import(directory:&Path)->Result<Template,String>{
    let root=apply::checked_root(directory)?;
    let manifest=apply::read_optional(&root,Path::new("manifest.ron"),MAX_TOTAL*4)?.ok_or("Нет manifest.ron.")?;
    let manifest:Manifest=decode(&manifest)?;
    if manifest.schema!=1{return Err("Неподдерживаемая версия манифеста.".into());}
    let mut t=manifest.template;t.validate()?;
    // Принимаем только файлы, объявленные самим шаблоном. Внешнее редактирование
    // файлов становится явным текстовым переопределением в импортируемой копии.
    let expected=templates::generate(&t,&t.name)?;
    for(p,content)in expected{
        let rel=PathBuf::from("files").join(model::file_path(&p)?);
        let actual=apply::read_optional(&root,&rel,MAX_FILE)?.ok_or_else(||format!("Нет ресурса {p}"))?;
        if actual!=content{t.files.insert(p,actual);}
    }
    if t.vscode.enabled&&!t.vscode.profile_source.is_empty(){
        t.vscode.profile_source=apply::read_optional(&root,Path::new("vscode/Embedded.code-profile"),MAX_FILE)?.ok_or("Нет файла VS Code.")?;
    }
    t.id=model::unique_id();t.revision=1;t.validate()?;templates::generate(&t,&t.name)?;
    Ok(t)
}
