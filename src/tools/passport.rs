//! Переносимый паспорт: намеренно ограниченное подмножество TOML (строковые поля).
use crate::{path::tool_key, tools::providers::valid_version};
use serde::{Serialize, Deserialize};
use std::{collections::BTreeMap, fs::{self, OpenOptions}, io::{Read, Write}, path::Path};
pub(crate) type Requirements = BTreeMap<String, String>;

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Bundle {
    pub name: String,
    pub requirements: Requirements,
}

pub(crate) fn builtins() -> Vec<Bundle> {
    [
        ("Embedded C/C++", "arm-none-eabi-gcc arm-none-eabi-gdb openocd cmake ninja git"),
        ("C/C++ Desktop", "gcc g++ gdb cmake ninja git"),
        ("Rust", "rustc cargo cargo-clippy rustfmt git"),
        ("Python", "python pip uv ruff pytest git"),
        ("Web", "node npm tsc eslint git"),
        ("Java", "java javac mvn gradle git"),
        ("DevOps", "docker kubectl terraform git"),
    ].into_iter().map(|(name, commands)| Bundle {
        name: name.into(), requirements: commands.split_whitespace().map(|c|(c.into(),"*".into())).collect()
    }).collect()
}

pub(crate) fn valid_tool(s: &str) -> bool {
    !s.is_empty() && s.len() <= 100 && !s.starts_with('-')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || ".-_+".contains(c))
        && s != "." && s != ".."
}
pub(crate) fn requirement(command: &str, version: &str) -> Result<(String,String), String> {
    let command = command.trim();
    let version = version.trim();
    if !valid_tool(command) || !(version == "*" || valid_version(version)) {
        return Err("Укажите имя команды и версию (например 3.12.8 или *).".into());
    }
    Ok((tool_key(command), version.into()))
}

pub(crate) fn parse_requirements(text: &str) -> Result<Requirements,String> {
    let mut result = Requirements::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let (command, version) = line.split_once('=').ok_or("Формат: команда=версия (или *).")?;
        let (command, version) = requirement(command,version)?;
        if result.insert(command,version).is_some() { return Err("Повторяющаяся команда.".into()); }
    }
    Ok(result)
}

#[derive(Clone, Default)]
pub(crate) struct Passport {
    pub name: String,
    pub bundle: bool,
    pub requirements: Requirements,
    pub environment: BTreeMap<String,String>,
}

fn quote(s: &str) -> String {
    let mut out = String::from("\""); 
    for c in s.chars() {
        match c { '\\'=>out.push_str("\\\\"), '"'=>out.push_str("\\\""),
            '\n'=>out.push_str("\\n"), '\r'=>out.push_str("\\r"), '\t'=>out.push_str("\\t"),
            c=>out.push(c) }
    }
    out.push('"'); out
}

fn unquote(s: &str) -> Result<String,String> {
    let s = s.trim();
    let inner = s.strip_prefix('"').and_then(|s|s.strip_suffix('"')).ok_or("Ожидается строка в кавычках.")?;
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push(match chars.next() {
                Some('\\')=>'\\', Some('"')=>'"', Some('n')=>'\n', Some('r')=>'\r', Some('t')=>'\t',
                _=>return Err("Неизвестная escape-последовательность.".into())
            }),
            '"' => return Err("Неэкранированная кавычка.".into()),
            c if c.is_control()=>return Err("Недопустимый символ.".into()),
            c=>out.push(c)
        }
    }
    Ok(out)
}

fn environment_key(s: &str) -> bool {
    s.chars().next().is_some_and(|c|c.is_ascii_alphabetic()||c=='_') && s.len() <= 120
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !["PATH","PYTHONHOME","VIRTUAL_ENV"].iter().any(|k|s.eq_ignore_ascii_case(k))
}

pub(crate) fn environment(text: &str) -> Result<BTreeMap<String,String>,String> {
    let mut result = BTreeMap::new();
    for line in text.lines().filter(|l|!l.trim().is_empty() && !l.trim_start().starts_with('#')) {
        let (name,value) = line.split_once('=').ok_or("Некорректная переменная окружения.")?;
        let name = name.trim();
        if !environment_key(name) || value.chars().any(char::is_control) { return Err(format!("Непереносимая переменная: {name}")); }
        result.insert(name.to_owned(),value.to_owned());
    }
    Ok(result)
}

impl Passport {
    pub fn encode(&self) -> String {
        let mut text = format!("# Dev Workspace passport v1\n[{}]\nname = {}\n\n[tools]\n",
            if self.bundle {"bundle"} else {"project"}, quote(&self.name));
        for (key,value) in &self.requirements { text.push_str(&format!("{} = {}\n",quote(key),quote(value))); }
        if !self.environment.is_empty() {
            text.push_str("\n[environment]\n");
            for (key,value) in &self.environment { text.push_str(&format!("{} = {}\n",quote(key),quote(value))); }
        }
        text
    }
    pub fn decode(text: &str) -> Result<Self,String> {
        let mut out = Self::default();
        let mut section = "";
        let mut header = false;
        let mut name = false;
        let mut tools = false;
        let mut environment = false;
        for line in text.lines().map(str::trim).filter(|l|!l.is_empty()&&!l.starts_with('#')) {
            if line.starts_with('[') {
                section = match line {
                    "[project]" | "[bundle]" if !header => {header=true;out.bundle=line=="[bundle]";"header"},
                    "[tools]" if header && !tools=>{tools=true;"tools"},
                    "[environment]" if header && !out.bundle && !environment => {environment=true;"environment"},
                    _=>return Err(format!("Неизвестный или повторный раздел: {line}"))
                };
                continue;
            }
            // Ключи команд/переменных не содержат '=' даже внутри кавычек.
            let (key,value) = line.split_once('=').ok_or("Ожидается ключ = \"строка\".")?;
            let key = key.trim();
            let key = if key.starts_with('"') {unquote(key)?} else {key.into()};
            let value = unquote(value)?;
            match section {
                "header" if key=="name" && !name => {name=true;out.name=value;},
                "tools" => {
                    let (key,value)=requirement(&key,&value)?;
                    if out.requirements.insert(key,value).is_some() {return Err("Повтор команды.".into());}
                }
                "environment" if environment_key(&key) && !value.chars().any(char::is_control) => {
                    if out.environment.insert(key,value).is_some() {return Err("Повтор переменной.".into());}
                }
                _=>return Err(format!("Недопустимое поле: {key}"))
            }
        }
        if !header || !name || !tools || out.name.trim().is_empty() {return Err("Необходимы имя и раздел [tools].".into());}
        Ok(out)
    }
    pub fn read(path:&Path)->Result<Self,String>{
        if !path.is_absolute(){return Err("Укажите абсолютный путь файла.".into());}
        let mut text=String::new();
        fs::File::open(path).map_err(|e|e.to_string())?.take(262145).read_to_string(&mut text).map_err(|e|e.to_string())?;
        if text.len()>262144{return Err("Паспорт превышает 256 КиБ.".into());}
        Self::decode(&text)
    }
    pub fn write(&self,path:&Path,overwrite:bool)->Result<(),String>{
        if !path.is_absolute(){return Err("Укажите абсолютный путь файла.".into());}
        let text=self.encode();
        Self::decode(&text)?;
        if text.len()>262144{return Err("Паспорт превышает 256 КиБ.".into());}
        let mut file=OpenOptions::new().write(true).create_new(!overwrite).create(overwrite).truncate(overwrite)
            .open(path).map_err(|e|e.to_string())?;
        file.write_all(text.as_bytes()).map_err(|e|e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn round_trip() {
        let p=Passport{name:"C++ \"test\"".into(),requirements:parse_requirements("gcc=15.2.0\ng++=*").unwrap(),
            ..Default::default()};
        let q=Passport::decode(&p.encode()).unwrap();
        assert_eq!(p.name,q.name);assert_eq!(p.requirements,q.requirements);
    }
    #[test] fn invalid_input() {
        assert!(parse_requirements("../gcc=1").is_err());
        assert!(parse_requirements("gcc=1\ngcc=2").is_err());
    }
}
