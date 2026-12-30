//! Детерминированная генерация текстовых конфигураций. Не запускает команды.
use super::model::*;
use crate::workspace::Task;
use std::collections::{BTreeMap,BTreeSet};

pub(crate) fn json(s:&str)->String{
    let mut out=String::from("\"");
    for c in s.chars(){match c{
        '\\'=>out.push_str("\\\\"),'"'=>out.push_str("\\\""),'\n'=>out.push_str("\\n"),'\r'=>out.push_str("\\r"),'\t'=>out.push_str("\\t"),
        c if c.is_control()=>out.push_str(&format!("\\u{:04x}",c as u32)),c=>out.push(c)
    }}out.push('"');out
}
fn list(values:impl IntoIterator<Item=String>)->String{format!("[{}]",values.into_iter().map(|s|json(&s)).collect::<Vec<_>>().join(", "))}
fn sh(s:&str)->String{format!("'{}'",s.replace('\'',"'\"'\"'"))}
fn lines(s:&str)->impl Iterator<Item=&str>{s.lines().map(str::trim).filter(|l|!l.is_empty())}
fn ext(id:&str)->Extension{Extension{id:id.into(),version:String::new(),required:true}}
fn task(name:&str,command:&str,args:Vec<String>)->Task{Task{name:name.into(),program:command.into(),args:args.join("\n"), ..Task::default()}}
fn strings(s:&[&str])->Vec<String>{s.iter().map(|v|(*v).into()).collect()}

pub(crate) fn builtins()->Vec<Template>{
    let base=|id:&str,name:&str,cat:&str|{let mut t=Template::new(name);t.id=id.into();t.category=cat.into();t};
    let mut c=base("builtin-cpp","C/C++ Desktop","C/C++");
    c.description="CMake, Ninja, качество и документация C/C++.".into();
    for k in ["gcc","g++","gdb","git"]{c.requirements.insert(k.into(),"*".into());}
    c.vscode.enabled=true;c.vscode.profile_name="C/C++ Development".into();c.vscode.server=LanguageServer::CppTools;
    c.vscode.extensions=vec![ext("ms-vscode.cpptools"),ext("ms-vscode.cmake-tools")];c.vscode.format_on_save=true;
    c.quality.format=true;c.quality.tidy=true;c.quality.docs=true;c.quality.editorconfig=true;c.quality.gitignore=false;c.build.enabled=true;
    let mut embedded=c.clone();embedded.id="builtin-embedded".into();embedded.name="Embedded C/C++".into();embedded.category="Embedded".into();
    embedded.description="ARM GNU, OpenOCD, CMake, качество; укажите toolchain вашего проекта.".into();
    embedded.requirements.clear();for k in ["arm-none-eabi-gcc","arm-none-eabi-gdb","openocd","git"]{embedded.requirements.insert(k.into(),"*".into());}
    embedded.vscode.profile_name="Embedded Dev".into();embedded.python.enabled=true;embedded.vscode.extensions.push(ext("ms-python.python"));
    embedded.ci.provider=CiProvider::Github;
    let mut python=base("builtin-python","Python","Python");python.python.enabled=true;python.vscode.enabled=true;
    python.vscode.profile_name="Python".into();python.vscode.extensions=vec![ext("ms-python.python")];
    python.requirements.insert("git".into(),"*".into());python.quality.editorconfig=true;
    let mut rust=base("builtin-rust","Rust","Rust");rust.vscode.enabled=true;rust.vscode.profile_name="Rust".into();rust.vscode.extensions=vec![ext("rust-lang.rust-analyzer")];
    for k in ["cargo","rustc","rustfmt","cargo-clippy","git"]{rust.requirements.insert(k.into(),"*".into());}
    rust.tasks=vec![task("Cargo build","cargo",strings(&["build"])),task("Cargo test","cargo",strings(&["test"])),task("Clippy","cargo",strings(&["clippy"]))];
    let mut web=base("builtin-web","Web","Web");web.vscode.enabled=true;web.vscode.profile_name="Web".into();
    for k in ["node","npm","git"]{web.requirements.insert(k.into(),"*".into());}
    vec![embedded,c,python,rust,web,base("builtin-empty","Пустой","Общие")]
}

/// Задачи генерируются только для включённых компонентов. Не запускаются при применении.
pub(crate) fn tasks(t:&Template)->Vec<Task>{
    let mut jobs=t.tasks.clone();
    let mut add=|j:Task|if !jobs.iter().any(|old|old.name==j.name){jobs.push(j)};
    if t.build.enabled{
        add(task("DW: Configure","cmake",strings(&["--preset","dw-debug"])));
        add(task("DW: Build","cmake",strings(&["--build","--preset","dw-debug"])));
        if t.build.tests{add(task("DW: Test","ctest",strings(&["--preset","dw-debug"])));}
    }
    if t.quality.docs{add(task("DW: Documentation","doxygen",strings(&["Doxyfile"])));}
    jobs
}

pub(crate) fn generate(t:&Template, project_name:&str)->Result<BTreeMap<String,String>,String>{
    t.validate()?;
    let mut files=BTreeMap::new();
    let q=&t.quality;
    if t.python.enabled && t.python.manager==PythonManager::Venv{
        files.insert(t.python.requirements_path.clone(),t.python.requirements_text.clone());
    }
    if t.vscode.enabled{
        let mut settings=vec![format!("  \"editor.formatOnSave\": {}",t.vscode.format_on_save)];
        let mut extensions:BTreeSet<_>=t.vscode.extensions.iter().filter(|e|e.required).map(|e|e.id.clone()).collect();
        if t.vscode.server==LanguageServer::CppTools{
            extensions.remove("llvm-vs-code-extensions.vscode-clangd");extensions.insert("ms-vscode.cpptools".into());
            if q.format{settings.push("  \"[c]\": { \"editor.defaultFormatter\": \"ms-vscode.cpptools\" }".into());settings.push("  \"[cpp]\": { \"editor.defaultFormatter\": \"ms-vscode.cpptools\" }".into());
                settings.push("  \"C_Cpp.clang_format_style\": \"file\"".into());}
            if t.build.enabled{settings.push(format!("  \"C_Cpp.default.compileCommands\": {}",json(&format!("${{workspaceFolder}}/{}/debug/compile_commands.json",t.build.dir))));}
            let includes=lines(&t.vscode.include_paths).map(|s|format!("${{workspaceFolder}}/{s}"));
            settings.push(format!("  \"C_Cpp.default.includePath\": {}",list(includes)));
        }else if t.vscode.server==LanguageServer::Clangd{
            extensions.remove("ms-vscode.cpptools");extensions.insert("llvm-vs-code-extensions.vscode-clangd".into());
            if q.format{for language in ["c","cpp"]{settings.push(format!("  \"[{language}]\": {{ \"editor.defaultFormatter\": \"llvm-vs-code-extensions.vscode-clangd\" }}"));}}
            if t.build.enabled{settings.push(format!("  \"clangd.arguments\": {}",list([format!("--compile-commands-dir={}/debug",t.build.dir)])));}
        }
        if t.python.enabled{settings.push(format!("  \"python.defaultInterpreterPath\": {}",json(&format!("${{workspaceFolder}}/{}",t.python.path))));}
        files.insert(".vscode/settings.json".into(),format!("{{\n{}\n}}\n",settings.join(",\n")));
        files.insert(".vscode/extensions.json".into(),format!("{{\n  \"recommendations\": {}\n}}\n",list(extensions)));
        let mut vs_jobs=tasks(t);
        if q.format {vs_jobs.push(task("DW: Format check (active file)","clang-format",strings(&["--dry-run","--Werror","${file}"])));}
        if q.tidy&&t.build.enabled{vs_jobs.push(task("DW: Clang-tidy (active file)","clang-tidy",vec!["-p".into(),format!("${{workspaceFolder}}/{}/debug",t.build.dir),"${file}".into()]));}
        let mut entries=Vec::new();
        for j in vs_jobs {
            entries.push(format!("    {{\"label\": {}, \"type\": \"process\", \"command\": {}, \"args\": {}, \"options\": {{\"cwd\": \"${{workspaceFolder}}\"}}, \"problemMatcher\": []}}",
                json(&j.name),json(&j.program),list(j.args.lines().map(str::to_owned))));
        }
        files.insert(".vscode/tasks.json".into(),format!("{{\n  \"version\": \"2.0.0\",\n  \"tasks\": [\n{}\n  ]\n}}\n",entries.join(",\n")));
    }
    if q.format{files.insert(".clang-format".into(),format!("BasedOnStyle: {}\nIndentWidth: {}\nColumnLimit: {}\nBreakBeforeBraces: {}\n",json(&q.style),q.indent,q.column,json(&q.braces)));}
    if q.tidy{files.insert(".clang-tidy".into(),format!("Checks: {}\nHeaderFilterRegex: {}\nWarningsAsErrors: ''\n",json(&q.checks),json(&q.header_filter)));}
    if q.docs{
        let name=if q.doc_name.is_empty(){project_name}else{&q.doc_name};
        // Doxygen quoted text uses literal values, not shell evaluation.
        let doc_text=format!("PROJECT_NAME = {}\nOUTPUT_DIRECTORY = {}\nINPUT = {}\nRECURSIVE = YES\nGENERATE_HTML = YES\nGENERATE_LATEX = NO\nHAVE_DOT = {}\n",
            json(name),json(&q.doc_output),lines(&q.doc_inputs).map(json).collect::<Vec<_>>().join(" "),if q.dot{"YES"}else{"NO"});
        files.insert("Doxyfile".into(),doc_text);
    }
    if q.editorconfig{files.insert(".editorconfig".into(),"root = true\n\n[*]\ncharset = utf-8\nend_of_line = lf\ninsert_final_newline = true\nindent_style = space\nindent_size = 4\n".into());}
    if q.gitignore{
        let mut out=String::from("# Dev Workspace local resources\n");
        if t.python.enabled{out.push_str(&format!("/{}/\n",t.python.path));}
        if t.build.enabled{out.push_str(&format!("/{}/\n",t.build.dir));}
        if q.docs{out.push_str(&format!("/{}/html/\n",q.doc_output));}
        out.push_str("/CMakeUserPresets.json\n");
        files.insert(".gitignore".into(),out);
    }
    if t.build.enabled{
        let mut configure=Vec::new();let mut build=Vec::new();let mut test=Vec::new();
        for (suffix,cmake_type) in [("debug","Debug"),("release","Release")]{
            let name=format!("dw-{suffix}");
            let toolchain=if t.build.toolchain.is_empty(){String::new()}else{format!(", \"toolchainFile\": {}",json(&format!("${{sourceDir}}/{}",t.build.toolchain)))};
            configure.push(format!("    {{\"name\": {}, \"generator\": {}, \"binaryDir\": {}, \"cacheVariables\": {{\"CMAKE_BUILD_TYPE\": {}, \"CMAKE_EXPORT_COMPILE_COMMANDS\": \"ON\", \"CMAKE_CXX_STANDARD\": {}}}{toolchain}}}",
                json(&name),json(&t.build.generator),json(&format!("${{sourceDir}}/{}/{suffix}",t.build.dir)),json(cmake_type),json(&t.build.standard)));
            build.push(format!("    {{\"name\": {}, \"configurePreset\": {}}}",json(&name),json(&name)));
            if t.build.tests{test.push(format!("    {{\"name\": {}, \"configurePreset\": {}, \"output\": {{\"outputOnFailure\": true}}}}",json(&name),json(&name)));}
        }
        files.insert("CMakePresets.json".into(),format!("{{\n  \"version\": 3,\n  \"configurePresets\": [\n{}\n  ],\n  \"buildPresets\": [\n{}\n  ],\n  \"testPresets\": [\n{}\n  ]\n}}\n",configure.join(",\n"),build.join(",\n"),test.join(",\n")));
    }
    if t.ci.provider!=CiProvider::None{
        let mut commands:Vec<(&str,String)>=Vec::new();
        if t.build.enabled{
            commands.push(("Configure","cmake --preset dw-debug".into()));
            commands.push(("Build","cmake --build --preset dw-debug".into()));
            if t.ci.tests&&t.build.tests{commands.push(("Test","ctest --preset dw-debug".into()));}
        }
        if t.ci.format&&q.format{commands.push(("Format check","git ls-files -z -- '*.c' '*.h' '*.cpp' '*.hpp' | xargs -0 -r clang-format --dry-run --Werror".into()));}
        if t.ci.tidy&&q.tidy&&t.build.enabled{commands.push(("Static analysis",format!("git ls-files -z -- '*.c' '*.cpp' | xargs -0 -r -n 1 clang-tidy -p {}",sh(&format!("{}/debug",t.build.dir)))));}
        if t.ci.docs&&q.docs{commands.push(("Documentation","doxygen Doxyfile".into()));}
        // Для отсутствующих компонентов не выдумываются команды.
        if commands.is_empty(){commands.push(("Configuration notice","echo 'Configure enabled build/test components before use'".into()));}
        if t.ci.provider==CiProvider::Github{
            let branch=if t.ci.branch.is_empty(){String::new()}else{format!("  push:\n    branches: [{}]\n",json(&t.ci.branch))};
            let mut yaml=format!("# Dev Workspace: проверьте runner, SDK и зависимости перед commit.\nname: {}\non:\n  workflow_dispatch:\n{branch}permissions:\n  contents: read\njobs:\n  checks:\n    runs-on: {}\n    steps:\n      - uses: {}\n",json(&t.ci.name),json(&t.ci.runner),json(&format!("actions/checkout@{}",t.ci.checkout_ref)));
            for(n,c)in commands{yaml.push_str(&format!("      - name: {}\n        run: {}\n",json(n),json(&c)));}
            files.insert(".github/workflows/dev-workspace-ci.yml".into(),yaml);
        }else{
            let mut yaml=String::from("# Dev Workspace: runner с установленными инструментами.\nstages: [check]\nchecks:\n  stage: check\n");
            if t.ci.runner!="ubuntu-latest"{yaml.push_str(&format!("  tags: [{}]\n",json(&t.ci.runner)));}
            yaml.push_str("  rules:\n    - when: manual\n  script:\n");
            for(_,c)in commands{yaml.push_str(&format!("    - {}\n",json(&c)));}
            files.insert(".gitlab-ci.yml".into(),yaml);
        }
    }
    for(p,text)in &t.files{files.insert(p.clone(),text.clone());}
    for p in &t.disabled{files.remove(p);}
    validate_files(&files)?;
    Ok(files)
}

pub(crate) fn validate_files(files:&BTreeMap<String,String>)->Result<(),String>{
    if files.len()>MAX_FILES{return Err("Слишком много файлов.".into());}
    let mut size=0;
    let mut seen=BTreeSet::new();
    for(p,text)in files{file_path(p)?;if !seen.insert(p.to_ascii_lowercase()){return Err(format!("Повтор пути без учёта регистра: {p}"));}
        size+=text.len();if text.len()>MAX_FILE||text.contains('\0'){return Err(format!("Ресурс слишком большой или бинарный: {p}"));}}
    if size>MAX_TOTAL{return Err("Слишком много данных.".into());}Ok(())
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn builtins_valid(){for t in builtins(){let f=generate(&t,"test").unwrap();assert!(f.len()<=MAX_FILES);}}
    #[test]fn disabled_components_have_no_files(){let t=Template::new("empty");assert!(generate(&t,"test").unwrap().is_empty());}
    #[test]fn escapes_json(){assert_eq!(json("a\"\\\n"),"\"a\\\"\\\\\\n\"");}
}
