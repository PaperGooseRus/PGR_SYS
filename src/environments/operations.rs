//! Явно запускаемые операции. Не изменяют глобальный PATH и не удаляют окружения.
use super::{apply,model::{self,PythonManager}};
use crate::{path::{executable,venv_bin},workspace::{self,Project,Task},tools::{detection,packages}};
use std::{fs,path::{Path,PathBuf},process::{Command,Output,Stdio}};

fn result(out:Output)->Result<String,String>{
    let mut text=format!("Код завершения: {}\n",out.status);
    for data in [&out.stdout,&out.stderr]{let limit=data.len().min(128*1024);text.push_str(&String::from_utf8_lossy(&data[..limit]));if limit<data.len(){text.push_str("\n[Вывод сокращён]");}text.push('\n');}
    if out.status.success(){Ok(text)}else{Err(text)}
}
fn run(mut command:Command,query:bool)->Result<String,String>{
    command.stdin(Stdio::null());
    if query{result(packages::query(command)?)}else{result(command.output().map_err(|e|e.to_string())?)}
}
fn program(path:&str,kind:&str)->Result<PathBuf,String>{
    let p=PathBuf::from(path.trim());
    let wrapper=cfg!(windows)&&kind=="code"&&p.is_file()&&p.extension().and_then(|e|e.to_str()).is_some_and(|e|e.eq_ignore_ascii_case("cmd"));
    if !p.is_absolute()||(!executable(&p)&&!wrapper){return Err(format!("Укажите абсолютный путь к исполняемому файлу {kind}."));}
    let lower=p.to_string_lossy().to_ascii_lowercase();
    if lower.contains("windowsapps"){return Err("Выберите настоящий инструмент, а не псевдоним WindowsApps.".into());}
    let stem=p.file_stem().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    let good=match kind{"python"=>stem.starts_with("python"),"uv"=>stem=="uv","code"=>stem=="code"||stem=="code-insiders",_=>false};
    if !good{return Err(format!("Неожиданное имя программы: {}",p.display()));}
    Ok(p)
}
fn py_command(p:&Path,root:&Path)->Command{
    let mut c=Command::new(p);c.current_dir(root).env_remove("PYTHONHOME").env_remove("PYTHONPATH").env_remove("VIRTUAL_ENV");c
}
pub(crate) fn environment(root:&Path,target:&str)->Result<(PathBuf,PathBuf),String>{
    let root=apply::checked_root(root)?;
    let p=PathBuf::from(target.trim());
    let dir=if p.is_absolute(){p}else{apply::guard(&root,&model::relative(&model::portable_path(target))?,false)?};
    if !dir.join("pyvenv.cfg").is_file(){return Err(format!("Нет pyvenv.cfg: {}",dir.display()));}
    let py=venv_bin(&dir).join(if cfg!(windows){"python.exe"}else{"python"});
    if !executable(&py){return Err(format!("Не найден Python: {}",py.display()));}
    Ok((dir,py))
}
pub(crate) fn create(root:&Path,target:&str,python:&str,uv:&str,manager:PythonManager,version:&str)->Result<String,String>{
    let root=apply::checked_root(root)?;
    let rel=model::relative(&model::portable_path(target))?;
    let target_path=apply::guard(&root,&rel,false)?;
    if fs::symlink_metadata(&target_path).is_ok(){return Err("Каталог уже существует. Для пересоздания задайте новый путь; старый не удаляется.".into());}
    let py=program(python,"python")?;
    let mut check=py_command(&py,&root);check.arg("--version");let output=workspace::check_version(check)?;
    if !model::version_matches(&output,version){return Err(format!("Требуется Python {version}, получено {output}"));}
    let dest=apply::guard(&root,&rel,true)?;
    // Не позволяем venv/uv использовать существующий каталог.
    fs::create_dir(&dest).map_err(|e|format!("Не удалось зарезервировать новый каталог: {e}"))?;
    let mut cmd=match manager{
        PythonManager::Venv=>{let mut c=py_command(&py,&root);c.args(["-I","-m","venv"]);c},
        PythonManager::Uv=>{let mut c=py_command(&program(uv,"uv")?,&root);c.args(["venv","--no-python-downloads","--python"]).arg(&py);c},
    };
    cmd.arg(&dest);
    let log=run(cmd,false)?;
    environment(&root,target)?;
    Ok(format!("{log}\nОкружение создано: {}. Подключите его к профилю отдельно.",dest.display()))
}
pub(crate) fn inspect(root:&Path,target:&str)->Result<String,String>{
    let (dir,py)=environment(root,target)?;
    let mut log=format!("Окружение: {}\n",dir.display());
    for args in [&["--version"][..], &["-I","-m","pip","list"][..], &["-I","-m","pip","check"][..]]{
        let mut c=py_command(&py,root);c.args(args);log.push_str(&format!("\n{}\n{}\n",args.join(" "),run(c,true).unwrap_or_else(|e|e)));
    }Ok(log)
}
pub(crate) fn sync(root:&Path,target:&str,uv:&str,manager:PythonManager,requirements:&str)->Result<String,String>{
    let (dir,py)=environment(root,target)?;
    let cmd=match manager{
        PythonManager::Venv=>{
            let rel=model::file_path(&model::portable_path(requirements))?;
            let req=apply::guard(root,&rel,false)?;
            if apply::read_optional(root,&rel,model::MAX_FILE)?.is_none(){return Err("Нет файла зависимостей. Сначала примените его.".into());}
            let mut c=py_command(&py,root);c.args(["-I","-m","pip","install","-r"]).arg(req);c
        }
        PythonManager::Uv=>{
            let rr=apply::checked_root(root)?;
            if !dir.starts_with(&rr){return Err("uv sync допускается только для окружения внутри проекта.".into());}
            for p in ["pyproject.toml","uv.lock"]{if apply::read_optional(root,Path::new(p),model::MAX_FILE)?.is_none(){return Err(format!("Для uv sync --locked необходим {p}."));}}
            let mut c=py_command(&program(uv,"uv")?,root);c.args(["sync","--locked","--no-python-downloads","--project"]).arg(root).env("UV_PROJECT_ENVIRONMENT",&dir);c
        }
    };
    run(cmd,false)
}
#[derive(Clone,Copy)]
pub(crate) enum CodeAction{Open,List,Install,Remove}
fn code_command(p:&Path,root:&Path,args:&[String])->Result<Command,String>{
    #[cfg(windows)]
    if p.extension().is_some_and(|x|x.eq_ignore_ascii_case("cmd")||x.eq_ignore_ascii_case("bat")){
        use std::os::windows::process::CommandExt;
        let shell=PathBuf::from(std::env::var_os("SystemRoot").ok_or("Не найден SystemRoot.")?).join("System32/cmd.exe");
        if !shell.is_absolute()||!shell.is_file(){return Err("Не найден cmd.exe.".into());}
        let p=p.to_string_lossy().into_owned();
        let safe=|s:&str| !s.chars().any(|c|c.is_control()||"%!^&|<>\"".contains(c));
        if !safe(&p)||args.iter().any(|a|!safe(a)){return Err("CLI cmd: недопустимый символ в пути или аргументе.".into());}
        let quoted=std::iter::once(p).chain(args.iter().cloned()).map(|s|format!("\"{s}\"")).collect::<Vec<_>>().join(" ");
        let mut c=Command::new(shell);c.args(["/D","/V:OFF","/S","/C"]).raw_arg(format!("\"{quoted}\"")).current_dir(root);return Ok(c);
    }
    let mut c=Command::new(p);c.current_dir(root).args(args);Ok(c)
}
pub(crate) fn code(root:&Path,cli:&str,profile:&str,action:CodeAction,extension:&str,version:&str)->Result<String,String>{
    let root=apply::checked_root(root)?;let p=program(cli,"code")?;
    if cfg!(windows)&&!matches!(action,CodeAction::Open)&&!p.extension().and_then(|e|e.to_str()).is_some_and(|e|e.eq_ignore_ascii_case("cmd")){return Err("Для управления расширениями Windows выберите CLI code.cmd, а не GUI Code.exe.".into());}
    if profile.trim().is_empty()||profile.starts_with('-')||profile.chars().any(char::is_control){return Err("Укажите подтверждённое имя профиля VS Code.".into());}
    let mut args=vec!["--profile".into(),profile.trim().into()];
    match action{
        CodeAction::Open=>args.push(root.to_string_lossy().into_owned()),
        CodeAction::List=>args.extend(["--list-extensions".into(),"--show-versions".into()]),
        CodeAction::Install|CodeAction::Remove=>{
            if !extension.contains('.')||extension.starts_with('-')||!extension.chars().all(|c|c.is_ascii_alphanumeric()||"-_.".contains(c)){return Err("Расширение: publisher.name.".into());}
            if !version.is_empty()&&(!model::version(version)||version=="*"){return Err("Укажите точную версию расширения или оставьте поле пустым.".into());}
            let install=matches!(action,CodeAction::Install);
            args.push(if install{"--install-extension"}else{"--uninstall-extension"}.into());
            args.push(if install&&!version.is_empty(){format!("{extension}@{version}")}else{extension.into()});
        }
    }
    let mut cmd=code_command(&p,&root,&args)?;
    if matches!(action,CodeAction::Open){
        let mut child=cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e|e.to_string())?;
        std::thread::spawn(move||{let _=child.wait();});
        Ok("VS Code запущен; проверьте выбранный профиль в редакторе.".into())
    }else{run(cmd,matches!(action,CodeAction::List))}
}
pub(crate) fn scan(project:&Project,index:usize)->Result<detection::Inventory,String>{detection::scan(&detection::Input::new(project,index))}
pub(crate) fn task(project:&Project,index:usize,task:&Task)->Result<String,String>{
    run(workspace::profile_command(project,&project.profiles[index],&task.program,&task.args)?,false)
}
pub(crate) fn check_tools(project:&Project,index:usize,requirements:std::collections::BTreeMap<String,String>)->Result<String,String>{
    let mut lines=Vec::new();
    for (name,version) in requirements {
        let args=crate::tools::catalog::CATALOG.iter().find(|s|s.command==name).map(|s|s.args).unwrap_or("--version");
        let check=workspace::profile_command(project,&project.profiles[index],&name,args).and_then(workspace::check_version);
        lines.push(match check{Ok(v)=>format!("{name} ({version}): {} — {v}",if model::version_matches(&v,&version){"OK"}else{"версия не соответствует"}),Err(e)=>format!("{name} ({version}): {e}")});
    }Ok(lines.join("\n"))
}

/// Файл проверки выбирается явно, только внутри проекта. Форматирование здесь не изменяет исходник.
pub(crate) fn quality_task(project:&Project,index:usize,source:&str,command:&str,build_dir:&str)->Result<String,String>{
    let root=project.root()?;
    let rel=model::relative(&model::portable_path(source))?;
    let p=apply::guard(&root,&rel,false)?;
    if !p.is_file(){return Err("Укажите существующий исходный файл проекта.".into());}
    let args=match command{
        "clang-format"=>format!("--dry-run\n--Werror\n{}",p.display()),
        "clang-tidy"=>{
            let dir=apply::guard(&root,&model::relative(&format!("{}/debug",model::portable_path(build_dir)))?,false)?;
            if !dir.join("compile_commands.json").is_file(){return Err("Сначала выполните конфигурацию CMake: отсутствует compile_commands.json.".into());}
            format!("-p\n{}\n{}",dir.display(),p.display())
        }
        _=>return Err("Неизвестная проверка.".into()),
    };
    if p.to_string_lossy().contains(['\r','\n']){return Err("Недопустимый путь.".into());}
    task(project,index,&Task{name:command.into(),program:command.into(),args})
}
