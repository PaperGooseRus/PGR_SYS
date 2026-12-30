//! Диагностика PATH и требований; не запускает найденные программы автоматически.
use crate::{path::{path_key, path_rows}, tools::{detection::{self, Tool}, versions::Probes}, workspace::Profile};
use std::{collections::{BTreeMap,HashSet},path::Path};

pub(crate) fn paths(root:&Path,profile:&Profile,tools:&BTreeMap<String,Tool>)->Vec<String>{
    let mut issues=Vec::new();
    let mut seen=HashSet::new();
    for row in path_rows(root,profile).into_iter().filter(|r|r.enabled) {
        if !row.dir.is_absolute() || !row.dir.is_dir() {
            issues.push(format!("Некорректный / отсутствующий PATH: {}",row.dir.display()));
        }
        if !seen.insert(path_key(&row.dir)) {
            issues.push(format!("Повтор PATH: {}",row.dir.display()));
        }
    }
    #[cfg(windows)]
    {
        let (machine,user)=crate::path::windows::registered_paths_by_scope();
        let system:HashSet<_>=machine.iter().map(|p|path_key(p)).collect();
        for dir in &user {
            if system.contains(&path_key(dir)){issues.push(format!("Системный и пользовательский PATH пересекаются: {}",dir.display()));}
        }
        for scope in [&machine,&user] {
            let mut seen=HashSet::new();
            for dir in scope {
                if !dir.is_dir(){issues.push(format!("Отсутствующий каталог PATH Windows: {}",dir.display()));}
                if !seen.insert(path_key(dir)){issues.push(format!("Повтор PATH Windows: {}",dir.display()));}
            }
        }
        for name in tools.keys() {
            let first=|dirs:&Vec<std::path::PathBuf>| dirs.iter().find_map(|dir|crate::path::directory_candidates(dir,name).into_iter().next().map(|(f,_)|f));
            if let (Some(a),Some(b))=(first(&machine),first(&user)) {
                if !detection::same_path(&a,&b){issues.push(format!("Конфликт системного и пользовательского PATH: {name}: {} / {}",a.display(),b.display()));}
            }
        }
    }
    for (name,tool) in tools {
        if let Some(error)=&tool.pin_error{issues.push(format!("Закрепление {name}: {error}"));}
        if let Some(pin)=profile.pins.get(name){
            if !pin.is_file(){issues.push(format!("Закреплённый файл {name} отсутствует: {}",pin.display()));}
            if let Some(file)=&tool.path_candidate{
                if !detection::same_path(pin,file){issues.push(format!("{name}: прямой запуск закреплён, PATH выбирает другой файл."));}
            }
        }
        if tool.locations.iter().filter(|l|l.detected()).count()>1 {
            issues.push(format!("{name}: несколько расположений; сравните версии и приоритет PATH."));
        }
    }
    issues
}
pub(crate) fn matches_version(text:&str,version:&str)->bool{
    text.split(|c:char|!c.is_ascii_alphanumeric()&&!".-+_".contains(c))
        .any(|token|token==version||token.strip_prefix('v')==Some(version))
}
pub(crate) fn requirement_status(name:&str,tool:Option<&Tool>,version:&str,probes:&Probes)->(&'static str,bool){
    let Some(tool)=tool else{return ("Не проверен",false);};
    let Some(file)=tool.active.as_ref().or(tool.path_candidate.as_ref()) else{
        return (if tool.found(){"Найден, но не активен"}else{"Не найден при текущем поиске"},false);
    };
    if !tool.locations.iter().any(|l|l.detected()&&detection::same_path(&l.file,file)){
        return ("Псевдоним или недоступный файл",false);
    }
    if version=="*"{return ("Доступен",true);}
    let expected = crate::tools::catalog::CATALOG.iter().find(|i|crate::path::tool_key(i.command)==name).map(|i|i.args).unwrap_or("--version");
    match probes.get(file).filter(|r|r.profile_context && r.arguments.trim()==expected).map(|r|&r.result) {
        Some(Ok(text)) if matches_version(text,version)=>("Версия совпадает",true),
        Some(Ok(_))=>("Версия не совпадает / не распознана",false),
        Some(Err(_))=>("Ошибка проверки версии",false),
        None=>("Нужна проверка версии",false),
    }
}
pub(crate) fn dependencies(name:&str)->&'static [&'static str]{
    match name{"cargo"|"cargo-clippy"|"rustfmt"=>&["rustc"],"npm"|"tsc"|"eslint"=>&["node"],
        "pip"|"pytest"|"ruff"|"pio"=>&["python"],"javac"|"mvn"|"gradle"=>&["java"],_=>&[]}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_version_token() {
        assert!(matches_version("node v20.12.1", "20.12.1"));
        assert!(!matches_version("gcc 15.2.10", "15.2.1"));
    }
}
