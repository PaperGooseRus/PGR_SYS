//! Экран окружений. Состояния библиотеки, проекта, плана и фоновой работы разделены.
use super::{apply::{self,Choice,History,Plan},model::{self,Binding,CiProvider,Extension,LanguageServer,PythonManager,Template},operations::{self,CodeAction},store::{self,Library},templates};
use crate::{path::PathEntry,tools::detection::Inventory,workspace::{self,Profile,Project,Task}};
use eframe::egui::{self,Color32,RichText};
use std::{path::{Path,PathBuf},sync::mpsc::{self,Receiver,TryRecvError},thread};

#[derive(Clone,Copy,PartialEq,Eq)]
enum Section{Profiles,Templates,Virtual,Code,History}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Detail{Composition,Settings,Profile}
#[derive(Clone,Copy)]
pub(crate) enum Navigate{Path,Tools,AddProfile,Ports,Processes}
enum Outcome{Log(String),Plan(Plan),History(History),Recovered(Vec<History>),Imported(Template),Inventory((String,String,Profile),Inventory)}
type Reply=Result<Outcome,String>;
struct Job{label:String,rx:Receiver<Reply>,scope:Option<(String,String,Profile)>}
pub(crate) struct Page{
    library:Library,dirty:bool,selected:String,filter:String,section:Section,detail:Detail,editor:Option<Template>,
    job:Option<Job>,log:String,scope:Option<(String,String,Profile)>,plan:Option<Plan>,plan_template:Option<Template>,
    planned_project_name:String,selected_file:usize,approve_write:bool,approve_run:bool,approve_attach:bool,copy_isolation:bool,approve_delete:bool,
    import_dir:String,raw_path:String,raw:String,profile_file:String,extension:String,extension_version:String,
    source_file:String,inventory:Option<Inventory>,navigate:Option<Navigate>,
}
fn field(ui:&mut egui::Ui,label:&str,value:&mut String){
    ui.label(label);ui.add(egui::TextEdit::singleline(value).desired_width(f32::INFINITY));
}
fn multi(ui:&mut egui::Ui,label:&str,value:&mut String,rows:usize){
    ui.label(label);ui.add(egui::TextEdit::multiline(value).desired_width(f32::INFINITY).desired_rows(rows).font(egui::TextStyle::Monospace));
}
fn action(ui:&mut egui::Ui,title:&str,enabled:bool)->bool{
    ui.add_enabled(enabled,egui::Button::new(title).min_size(egui::vec2(168.0,32.0))).clicked()
}
fn info(ui:&mut egui::Ui,text:&str){ui.label(RichText::new(text).weak());}
fn heading(ui:&mut egui::Ui,text:&str){ui.add_space(8.0);ui.heading(text);ui.separator();}
fn combo<T:Copy+PartialEq>(ui:&mut egui::Ui,id:&str,value:&mut T,items:&[(T,&str)]){
    egui::ComboBox::from_id_salt(id).selected_text(items.iter().find(|(v,_)|*v==*value).map(|(_,s)|*s).unwrap_or("—")).show_ui(ui,|ui|{
        for (v,s) in items {ui.selectable_value(value,*v,*s);}
    });
}
fn tools_field(ui:&mut egui::Ui,inventory:Option<&Inventory>,name:&str,text:&mut String){
    field(ui,&format!("Путь к {name}"),text);
    if let Some(tool)=inventory.and_then(|i|i.tools.get(name)){
        egui::ComboBox::from_id_salt(("env_tool",name)).width(ui.available_width().min(600.0)).selected_text("Выбрать обнаруженный файл").show_ui(ui,|ui|{
            for l in &tool.locations {
                if l.can_probe(){let p=l.file.to_string_lossy().into_owned();if ui.selectable_label(*text==p,&p).clicked(){*text=p;}}
            }
        });
    }
}
impl Page{
    pub fn new(storage:Option<&dyn eframe::Storage>)->Self{
        let library=storage.and_then(|s|eframe::get_value(s,store::KEY)).unwrap_or_default();
        Self{library,dirty:false,selected:"builtin-embedded".into(),filter:String::new(),section:Section::Templates,detail:Detail::Composition,
            editor:None,job:None,log:String::new(),scope:None,plan:None,plan_template:None,planned_project_name:String::new(),selected_file:0,
            approve_write:false,approve_run:false,approve_attach:false,copy_isolation:false,approve_delete:false,import_dir:String::new(),raw_path:String::new(),raw:String::new(),
            profile_file:String::new(),extension:String::new(),extension_version:String::new(),source_file:String::new(),inventory:None,navigate:None}
    }
    pub fn go_profile(&mut self){ self.section=Section::Profiles; }
    pub fn go_code(&mut self){ self.section=Section::Code; }
    pub fn activity(&self)->Option<&str>{self.job.as_ref().map(|j|j.label.as_str())}
    pub fn invalidate_context(&mut self){self.scope=None;self.clear_plan();self.approve_run=false;self.inventory=None;}
    pub fn busy(&self)->bool{self.job.is_some()}
    pub fn take_navigation(&mut self)->Option<Navigate>{self.navigate.take()}
    pub fn save(&mut self,frame:&mut eframe::Frame){
        if self.dirty{if let Some(storage)=frame.storage_mut(){eframe::set_value(storage,store::KEY,&self.library);storage.flush();self.dirty=false;}}
    }
    fn start(&mut self,ui:&egui::Ui,label:&str,work:impl FnOnce()->Reply+Send+'static){
        if self.busy(){return;}
        let(tx,rx)=mpsc::channel();let ctx=ui.ctx().clone();
        thread::spawn(move||{let _=tx.send(work());ctx.request_repaint();});
        self.job=Some(Job{label:label.into(),rx,scope:self.scope.clone()});self.approve_run=false;self.approve_write=false;self.approve_attach=false;
    }
    pub fn poll(&mut self,_ctx:&egui::Context){
        let reply=match self.job.as_ref().map(|j|j.rx.try_recv()){
            Some(Ok(r))=>r,Some(Err(TryRecvError::Disconnected))=>Err("Фоновая операция прервана.".into()),_=>return,
        };
        let same_scope=self.job.as_ref().is_some_and(|j|j.scope==self.scope);
        self.job=None;
        match reply{
            Err(e)=>self.log=format!("Ошибка: {e}"),
            Ok(Outcome::Log(s))=>self.log=s,
            Ok(Outcome::Plan(p))=>{if !same_scope{self.log="Контекст предпросмотра изменился; создайте новый план.".into();return;} self.log="Предпросмотр готов. Проверьте каждый конфликт.".into();self.plan=Some(p);self.selected_file=0;},
            Ok(Outcome::History(h))=>{
                self.log=h.result.clone();
                if let Some(old)=self.library.history.iter_mut().find(|x|x.id==h.id){*old=h;}else{self.library.history.insert(0,h);}
                self.dirty=true;self.plan=None;
            }
            Ok(Outcome::Recovered(items))=>{let mut count=0;for h in items{if !self.library.history.iter().any(|x|x.id==h.id){self.library.history.push(h);count+=1;}}
                self.log=format!("Новых резервных копий: {count}");self.dirty=true;},
            Ok(Outcome::Imported(t))=>{self.editor=Some(t);self.section=Section::Templates;self.detail=Detail::Settings;self.clear_plan();self.log="Импортирован черновик. Проверьте все ресурсы перед сохранением.".into();},
            Ok(Outcome::Inventory(scope,i))=>{self.log=format!("Обнаружение завершено. Инструментов: {}. {}",i.tools.len(),i.issues.join("; "));if self.scope.as_ref()==Some(&scope){self.inventory=Some(i);} }
        }
    }
    fn clear_plan(&mut self){self.plan=None;self.plan_template=None;self.approve_write=false;self.approve_attach=false;self.approve_delete=false;}
    fn all(&self)->Vec<Template>{let mut t=templates::builtins();t.extend(self.library.templates.iter().cloned());t}
    fn selected(&self)->Template{self.all().into_iter().find(|t|t.id==self.selected).unwrap_or_else(||templates::builtins().remove(0))}
    fn effective(&self,p:&Profile,t:&Template)->Template{
        if p.environment.snapshot.as_ref().is_some_and(|x|x.id==t.id){p.environment.effective(t)}else{t.clone()}
    }
    fn scope_changed(&mut self,p:&Project,i:usize){
        let scope=(p.id.clone(),p.directory.clone(),p.profiles[i].clone());
        if self.scope.as_ref()!=Some(&scope){self.scope=Some(scope);self.clear_plan();self.approve_run=false;self.inventory=None;}
    }
    pub fn show(&mut self,ui:&mut egui::Ui,project:&mut Project,index:usize,applied:bool,other_busy:bool){
        self.scope_changed(project,index);
        ui.horizontal(|ui|{
            ui.heading("Окружение");
            ui.separator();ui.label(&project.profiles[index].name);
            if !applied{ui.colored_label(Color32::YELLOW,"Черновик профиля");}
        });
        ui.horizontal_wrapped(|ui|{
            for (s,label) in [(Section::Profiles,"Профили проекта"),(Section::Templates,"Шаблоны"),(Section::Virtual,"Виртуальные окружения"),(Section::Code,"VS Code"),(Section::History,"История")]{
                if ui.selectable_label(self.section==s,label).clicked(){self.section=s;self.approve_run=false;}
            }
        });ui.separator();
        let idle=!self.busy()&&!other_busy;
        if let Some(j)=&self.job{ui.horizontal(|ui|{ui.spinner();ui.label(&j.label);});}
        if other_busy{info(ui,"Дождитесь завершения операции на вкладке «Инструменты».");}
        let height=(ui.available_height()-if self.log.is_empty(){6.0}else{130.0}).max(120.0);
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(),height),egui::Layout::top_down(egui::Align::Min),|ui|{
            egui::ScrollArea::vertical().id_salt("env_main").max_height(height).auto_shrink([false,false]).show(ui,|ui|{
                ui.set_min_width(ui.available_width());
                match self.section{
                    Section::Profiles=>self.profile_page(ui,project,index,applied,idle),
                    Section::Templates=>self.template_page(ui,project,index,applied,idle),
                    Section::Virtual=>self.virtual_page(ui,project,index,applied,idle),
                    Section::Code=>self.code_page(ui,project,index,applied,idle),
                    Section::History=>self.history_page(ui,project,idle),
                }
            });
        });
        if !self.log.is_empty(){ui.separator();ui.horizontal(|ui|{ui.label(RichText::new("Результат").strong());if ui.small_button("Очистить").clicked(){self.log.clear();}});
            egui::ScrollArea::vertical().id_salt("env_log").max_height(96.0).show(ui,|ui|{ui.label(RichText::new(&self.log).monospace());});
        }
    }
    fn template_page(&mut self,ui:&mut egui::Ui,project:&mut Project,index:usize,applied:bool,idle:bool){
        let all=self.all();let t=self.selected();
        ui.horizontal_wrapped(|ui|{
            if action(ui,"Создать",idle&&self.editor.is_none()){self.editor=Some(Template::new("Новый шаблон"));self.detail=Detail::Settings;self.clear_plan();}
            if action(ui,"Копировать",idle&&self.editor.is_none()){let mut copy=t.clone();copy.id=model::unique_id();copy.name.push_str(" — копия");copy.revision=1;self.editor=Some(copy);self.detail=Detail::Settings;self.clear_plan();}
            if action(ui,"Из профиля",idle&&self.editor.is_none()){
                let p=&project.profiles[index];let mut copy=Template::new(&format!("{} — {}",project.name,p.name));
                copy.requirements=p.requirements.clone();copy.paths=p.paths.iter().filter(|x|model::relative(&model::portable_path(&x.directory)).is_ok()).map(|x|{let mut x=x.clone();x.directory=model::portable_path(&x.directory);x}).collect();
                copy.isolated=p.isolated_path;copy.tasks=p.tasks.iter().filter(|x|!x.program.is_empty()&&!x.args.contains('\\')&&!x.args.contains(":/")).cloned().collect();
                if let Some(s)=&p.environment.snapshot{copy.python=s.python.clone();copy.vscode=s.vscode.clone();copy.quality=s.quality.clone();copy.build=s.build.clone();copy.ci=s.ci.clone();copy.files=s.files.clone();copy.disabled=s.disabled.clone();}
                self.editor=Some(copy);self.detail=Detail::Settings;self.clear_plan();self.log="Локальные пути, переменные, пины и секреты не скопированы. Проверьте задачи и ресурсы.".into();
            }
        });
        ui.columns(2,|cols|{
            let left=&mut cols[0];field(left,"Поиск шаблонов",&mut self.filter);
            egui::ScrollArea::vertical().id_salt("env_library").max_height(240.0).show(left,|ui|{
                let filter=self.filter.to_lowercase();
                for x in all.iter().filter(|x|format!("{} {}",x.name,x.category).to_lowercase().contains(&filter)){
                    if ui.add_enabled(self.editor.is_none()&&idle,egui::Button::new(format!("{}  ·  r{} · {}",x.name,x.revision,x.category)).fill(if self.selected==x.id{ui.visuals().selection.bg_fill}else{ui.visuals().widgets.inactive.bg_fill})).clicked(){self.selected=x.id.clone();self.detail=Detail::Composition;self.clear_plan();}
                }
            });
            let right=&mut cols[1];right.heading(if let Some(edit)=&self.editor{&edit.name}else{&t.name});
            if self.editor.is_none(){
                info(right,&format!("{} · ревизия {}",t.category,t.revision));right.label(&t.description);
                if let Some(s)=&project.profiles[index].environment.snapshot{right.label(format!("Подключён: {} r{}",s.name,s.revision));if s.id==t.id&&s.revision<t.revision{right.colored_label(Color32::YELLOW,"Доступна новая ревизия");}}
                right.horizontal_wrapped(|ui|{
                    if action(ui,"Редактировать",idle&&!t.id.starts_with("builtin-")){self.editor=Some(t.clone());self.detail=Detail::Settings;self.clear_plan();}
                    if action(ui,"Удалить из библиотеки",idle&&!t.id.starts_with("builtin-")&&self.approve_delete){self.library.templates.retain(|x|x.id!=t.id);self.selected="builtin-embedded".into();self.dirty=true;self.clear_plan();}
                });
                if !t.id.starts_with("builtin-"){right.checkbox(&mut self.approve_delete,"Подтверждаю удаление только из библиотеки");}
            }else{info(right,"Черновик шаблона не влияет на подключённые проекты.");}
        });
        if self.editor.is_some(){
            self.edit_page(ui,project,idle);
            return;
        }
        ui.separator();
        ui.horizontal_wrapped(|ui|{
            for (d,name) in [(Detail::Composition,"Состав и применение"),(Detail::Settings,"Импорт / экспорт"),(Detail::Profile,"Профиль проекта")]{
                if ui.selectable_label(self.detail==d,name).clicked(){self.detail=d;self.approve_attach=false;}
            }
        });
        match self.detail{
            Detail::Composition=>self.composition(ui,project,index,&t,applied,idle),
            Detail::Settings=>{
                field(ui,"Абсолютная папка импорта / нового экспорта",&mut self.import_dir);
                ui.horizontal_wrapped(|ui|{
                    if action(ui,"Импорт",idle){let dir=PathBuf::from(self.import_dir.trim());self.start(ui,"Чтение шаблона",move||store::import(&dir).map(Outcome::Imported));}
                    if action(ui,"Экспорт",idle){let dir=PathBuf::from(self.import_dir.trim());let t=t.clone();self.start(ui,"Экспорт шаблона",move||store::export(&dir,&t).map(Outcome::Log));}
                });info(ui,"Импорт не запускает команды. Перед сохранением проверьте содержимое, не переносите пароли и токены.");
            },
            Detail::Profile=>self.profile_page(ui,project,index,applied,idle),
        }
    }
    fn edit_page(&mut self,ui:&mut egui::Ui,project:&Project,idle:bool){
        let Some(mut t)=self.editor.take()else{return;};
        let mut keep=true;
        field(ui,"Название",&mut t.name);field(ui,"Категория",&mut t.category);multi(ui,"Описание",&mut t.description,2);
        egui::CollapsingHeader::new("Требования, PATH, переменные и задачи").default_open(true).show(ui,|ui|{
            let mut remove=None;
            for(k,v)in &mut t.requirements{ui.horizontal(|ui|{ui.label(k);ui.text_edit_singleline(v);if ui.small_button("×").clicked(){remove=Some(k.clone());}});}
            if let Some(k)=remove{t.requirements.remove(&k);}
            if ui.small_button("Добавить требование").clicked(){let mut n=1;while t.requirements.contains_key(&format!("tool-{n}")){n+=1;}t.requirements.insert(format!("tool-{n}"),"*".into());}
            // Ключ редактируется отдельным полем, чтобы BTreeMap не нарушала инварианты.
            let keys=t.requirements.keys().cloned().collect::<Vec<_>>();
            for k in keys{if k.starts_with("tool-"){let mut name=k.clone();ui.horizontal(|ui|{ui.label("Команда");ui.text_edit_singleline(&mut name);if ui.small_button("Переименовать").clicked()&&name!=k&&!t.requirements.contains_key(&name){if let Some(v)=t.requirements.remove(&k){t.requirements.insert(name,v);}}});}}
            let mut remove=None;
            for(i,p)in t.paths.iter_mut().enumerate(){ui.horizontal(|ui|{ui.text_edit_singleline(&mut p.directory);if ui.small_button("×").clicked(){remove=Some(i);}});}
            if let Some(i)=remove{t.paths.remove(i);}
            if ui.small_button("Добавить относительный PATH").clicked(){t.paths.push(PathEntry::new("tools/bin"));}
            ui.checkbox(&mut t.isolated,"Изолировать PATH при явном подключении");
            multi(ui,"Переносимые переменные ИМЯ=значение (без секретов)",&mut t.variables,3);
            let mut remove=None;
            for(i,j)in t.tasks.iter_mut().enumerate(){ui.group(|ui|{field(ui,"Название задачи",&mut j.name);field(ui,"Команда",&mut j.program);multi(ui,"Аргументы, по одному на строку",&mut j.args,2);if ui.small_button("Удалить задачу").clicked(){remove=Some(i);}});}
            if let Some(i)=remove{t.tasks.remove(i);}
            if ui.button("Добавить задачу").clicked(){t.tasks.push(Task::default());}
        });
        egui::CollapsingHeader::new("Python / uv").show(ui,|ui|{
            ui.checkbox(&mut t.python.enabled,"Включить");combo(ui,"template_python",&mut t.python.manager,&[(PythonManager::Venv,"venv + pip"),(PythonManager::Uv,"uv")]);
            field(ui,"Версия Python (*, 3.12.x, 3.12.5)",&mut t.python.version);field(ui,"Относительный путь окружения",&mut t.python.path);
            field(ui,"Файл зависимостей",&mut t.python.requirements_path);multi(ui,"Содержимое requirements",&mut t.python.requirements_text,4);
        });
        egui::CollapsingHeader::new("VS Code и расширения").show(ui,|ui|{
            ui.checkbox(&mut t.vscode.enabled,"Включить");field(ui,"Имя нативного профиля",&mut t.vscode.profile_name);
            combo(ui,"server",&mut t.vscode.server,&[(LanguageServer::None,"Без C/C++ сервера"),(LanguageServer::CppTools,"Microsoft C/C++"),(LanguageServer::Clangd,"clangd")]);
            ui.checkbox(&mut t.vscode.format_on_save,"Форматировать при сохранении");multi(ui,"Относительные include paths",&mut t.vscode.include_paths,2);
            let mut remove=None;
            for(i,x)in t.vscode.extensions.iter_mut().enumerate(){ui.horizontal_wrapped(|ui|{ui.text_edit_singleline(&mut x.id);ui.add(egui::TextEdit::singleline(&mut x.version).desired_width(90.0).hint_text("Версия"));ui.checkbox(&mut x.required,"Обяз.");if ui.small_button("×").clicked(){remove=Some(i);}});}
            if let Some(i)=remove{t.vscode.extensions.remove(i);}
            if ui.small_button("Добавить расширение").clicked(){t.vscode.extensions.push(Extension{required:true,..Default::default()});}
            field(ui,"Абсолютный путь к экспортированному .code-profile",&mut self.profile_file);
            if action(ui,"Загрузить профиль",idle){
                let p=PathBuf::from(self.profile_file.trim());
                let res=(||{if !p.is_absolute()||p.extension().and_then(|e|e.to_str())!=Some("code-profile"){return Err("Нужен абсолютный путь к .code-profile.".into());}
                    let parent=p.parent().ok_or("Нет родительского каталога.")?;let name=p.file_name().ok_or("Нет имени файла.")?;
                    apply::read_optional(parent,Path::new(name),model::MAX_FILE)?.ok_or("Файл не найден.".into())})();
                match res{Ok(s)=>{t.vscode.profile_source=s;self.log="Профиль загружен как текст. Импорт в VS Code выполняется вручную.".into();},Err(e)=>self.log=e}
            }
            ui.label(format!("Размер нативного профиля: {} байт",t.vscode.profile_source.len()));if ui.small_button("Исключить нативный профиль").clicked(){t.vscode.profile_source.clear();}
        });
        egui::CollapsingHeader::new("Качество кода и документация").show(ui,|ui|{
            ui.checkbox(&mut t.quality.format,"clang-format");field(ui,"BasedOnStyle",&mut t.quality.style);
            ui.horizontal(|ui|{ui.label("IndentWidth");ui.add(egui::DragValue::new(&mut t.quality.indent).range(1..=16));ui.label("ColumnLimit");ui.add(egui::DragValue::new(&mut t.quality.column).range(0..=300));});
            field(ui,"BreakBeforeBraces",&mut t.quality.braces);ui.checkbox(&mut t.quality.tidy,"clang-tidy");field(ui,"Checks",&mut t.quality.checks);field(ui,"HeaderFilterRegex",&mut t.quality.header_filter);
            ui.checkbox(&mut t.quality.docs,"Doxygen");field(ui,"Имя документации (пусто — проект)",&mut t.quality.doc_name);multi(ui,"INPUT, пути по одному на строку",&mut t.quality.doc_inputs,2);field(ui,"OUTPUT_DIRECTORY",&mut t.quality.doc_output);
            ui.checkbox(&mut t.quality.dot,"Graphviz / dot");ui.checkbox(&mut t.quality.editorconfig,".editorconfig");ui.checkbox(&mut t.quality.gitignore,".gitignore (отдельное подтверждение при конфликте)");
        });
        egui::CollapsingHeader::new("CMake и CI/CD").show(ui,|ui|{
            ui.checkbox(&mut t.build.enabled,"CMake presets");field(ui,"Генератор (Ninja / Unix Makefiles / MinGW Makefiles)",&mut t.build.generator);
            field(ui,"Каталог сборки",&mut t.build.dir);field(ui,"Относительный toolchain-файл",&mut t.build.toolchain);field(ui,"C++ standard",&mut t.build.standard);ui.checkbox(&mut t.build.tests,"CTest");
            combo(ui,"ci_provider",&mut t.ci.provider,&[(CiProvider::None,"Нет"),(CiProvider::Github,"GitHub Actions"),(CiProvider::Gitlab,"GitLab CI")]);
            field(ui,"Название workflow",&mut t.ci.name);field(ui,"Runner / тег",&mut t.ci.runner);field(ui,"Ветка push",&mut t.ci.branch);field(ui,"Версия actions/checkout",&mut t.ci.checkout_ref);
            ui.horizontal_wrapped(|ui|{ui.checkbox(&mut t.ci.tests,"Тесты");ui.checkbox(&mut t.ci.format,"Формат");ui.checkbox(&mut t.ci.tidy,"Анализ");ui.checkbox(&mut t.ci.docs,"Документация");});
            info(ui,"Только локальные YAML-файлы; отправки в Git и выполнения pipeline нет.");
        });
        egui::CollapsingHeader::new("Файлы, переопределения и launch.json").show(ui,|ui|{
            if let Ok(files)=templates::generate(&t,&project.name){for(p,s)in files{ui.horizontal_wrapped(|ui|{ui.label(&p);if ui.small_button("Открыть").clicked(){self.raw_path=p.clone();self.raw=s;}
                if ui.small_button("Исключить").clicked(){t.disabled.insert(p);}});}}
            let disabled=t.disabled.iter().cloned().collect::<Vec<_>>();
            for p in disabled{ui.horizontal(|ui|{ui.label(format!("Исключён: {p}"));if ui.small_button("Включить").clicked(){t.disabled.remove(&p);}});}
            field(ui,"Относительный путь ресурса",&mut self.raw_path);multi(ui,"Текст конфигурации (например .vscode/launch.json)",&mut self.raw,8);
            ui.horizontal_wrapped(|ui|{
                if action(ui,"Из проекта",idle){match project.root().and_then(|r|model::file_path(&self.raw_path).and_then(|p|apply::read_optional(&r,&p,model::MAX_FILE))).and_then(|s|s.ok_or("Файл не найден.".into())){Ok(s)=>self.raw=s,Err(e)=>self.log=e}}
                if action(ui,"Сохранить текст",idle){match model::file_path(&self.raw_path){Ok(_)=>{t.files.insert(self.raw_path.clone(),self.raw.clone());t.disabled.remove(&self.raw_path);},Err(e)=>self.log=e}}
                if action(ui,"Сбросить текст",idle){t.files.remove(&self.raw_path);}
            });
        });
        ui.separator();
        ui.horizontal_wrapped(|ui|{
            if action(ui,"Сохранить шаблон",idle){
                let mut candidate=t.clone();
                if let Some(old)=self.library.templates.iter().find(|x|x.id==candidate.id){candidate.revision=old.revision.saturating_add(1);}
                match templates::generate(&candidate,&project.name){
                    Ok(_)=>{if let Some(old)=self.library.templates.iter_mut().find(|x|x.id==candidate.id){*old=candidate.clone();}else{self.library.templates.push(candidate.clone());}self.selected=candidate.id;keep=false;self.dirty=true;self.detail=Detail::Composition;self.clear_plan();self.log="Шаблон сохранён. Подключённые ревизии не изменены.".into();}
                    Err(e)=>self.log=e,
                }
            }
            if action(ui,"Отменить правки",idle){keep=false;self.raw.clear();self.raw_path.clear();self.detail=Detail::Composition;self.clear_plan();}
        });
        if keep{self.editor=Some(t);}
    }
    fn composition(&mut self,ui:&mut egui::Ui,project:&mut Project,index:usize,template:&Template,applied:bool,idle:bool){
        let t=self.effective(&project.profiles[index],template);
        let req=t.requirements();
        ui.horizontal_wrapped(|ui|{
            for (label,on) in [("Python",t.python.enabled),("VS Code",t.vscode.enabled),("clang-format",t.quality.format),("clang-tidy",t.quality.tidy),("Doxygen",t.quality.docs),("CMake",t.build.enabled),("CI/CD",t.ci.provider!=CiProvider::None)]{
                ui.label(RichText::new(format!("{} {label}",if on{"✓"}else{"—"})).color(if on{Color32::LIGHT_GREEN}else{Color32::GRAY}));
            }
        });
        heading(ui,"Требования к инструментам");
        for (k,v) in &req {
            let status=self.inventory.as_ref().and_then(|i|i.tools.get(k)).map(|t|if t.active.is_some(){"В PATH профиля"}else if t.found(){"Найден, но не активен"}else{"Не найден"}).unwrap_or("Не проверен");
            ui.horizontal_wrapped(|ui|{ui.label(RichText::new(k).strong());ui.label(v);info(ui,status);});
        }
        ui.horizontal_wrapped(|ui|{
            if action(ui,"Обнаружить",idle){let p=project.clone();self.start(ui,"Поиск инструментов",move||operations::scan(&p,index).map(|i|Outcome::Inventory((p.id.clone(),p.directory.clone(),p.profiles[index].clone()),i)));}
            if action(ui,"Проверить версии",idle&&applied&&self.approve_run){let p=project.clone();self.start(ui,"Проверка версий инструментов",move||operations::check_tools(&p,index,req).map(Outcome::Log));}
            if action(ui,"Инструменты",!self.busy()){self.navigate=Some(Navigate::Tools);}
        });
        ui.checkbox(&mut self.approve_run,"Доверяю инструментам проекта и разрешаю запуск проверок");
        heading(ui,"Подключение к профилю");
        let old=project.profiles[index].environment.snapshot.clone();
        if let Some(s)=&old{ui.label(format!("Текущий снимок: {} r{}",s.name,s.revision));
            if s.id==t.id&&s.revision!=t.revision{ui.colored_label(Color32::YELLOW,"Доступна новая ревизия. Подключение обновит снимок, но сохранит локальные настройки.");}
        }
        egui::CollapsingHeader::new("План изменения профиля").default_open(true).show(ui,|ui|{
            let p=&project.profiles[index];
            for (name,required) in template.requirements(){
                if let Some(local)=p.requirements.get(&name){
                    ui.label(format!("{name}: сохранится {local} (шаблон {required})"));
                }else{ui.label(format!("{name}: добавится {required}"));}
            }
            for path in &template.paths{
                ui.label(format!("PATH {}: {}",path.directory,if p.paths.iter().any(|v|v.directory.eq_ignore_ascii_case(&path.directory)){"уже есть"}else{"добавится"}));
            }
            if let Ok(vars)=model::parse_vars(&template.variables){for(name,_)in vars{
                ui.label(format!("Переменная {name}: {}",if p.variables.lines().filter_map(|l|l.split_once('=')).any(|(k,_)|k.trim().eq_ignore_ascii_case(&name)){"сохранится локальная"}else{"добавится"}));
            }}
            for task in templates::tasks(template){ui.label(format!("Задача {}: {}",task.name,if p.tasks.iter().any(|x|x.name==task.name){"сохранится локальная"}else{"добавится"}));}
            info(ui,"Существующее venv, абсолютные пути, пины и настройки менеджеров не заменяются.");
        });
        ui.checkbox(&mut self.approve_attach,"Перенести отсутствующие требования, PATH, переменные и задачи в черновик");
        ui.checkbox(&mut self.copy_isolation,"Также скопировать флаг изоляции PATH");
        ui.horizontal_wrapped(|ui|{
            if action(ui,"Подключить / обновить",idle&&self.approve_attach){
                let p=&mut project.profiles[index];
                match Binding::attach(p,template,self.copy_isolation){
                    Ok(report)=>{for task in templates::tasks(template){if !p.tasks.iter().any(|old|old.name==task.name){let mut task=task;task.id=model::unique_id();task.provenance=format!("{} · r{}",template.id,template.revision);p.tasks.push(task);}}
                        self.clear_plan();self.log=report.join("\n");}
                    Err(e)=>self.log=e,
                }
            }
            if action(ui,"Локальные настройки",idle){self.section=Section::Profiles;}
            if action(ui,"Текущий снимок",idle&&old.is_some()){
                if let Some(s)=project.profiles[index].environment.snapshot.clone(){
                    // Снимок доступен отдельно от последней версии библиотеки.
                    let effective=self.effective(&project.profiles[index],&s);self.preview(ui,project,index,effective);
                }
            }
        });
        heading(ui,"Файлы проекта");
        if action(ui,"Предпросмотр",idle){self.preview(ui,project,index,t.clone());}
        if self.plan.is_none(){
            match templates::generate(&t,&project.name){Ok(files)=>{for(p,_)in files{ui.label(format!("{p} — не проверен"));}},Err(e)=>{ui.colored_label(Color32::LIGHT_RED,e);}}
            info(ui,"Предпросмотр сравнит содержимое. Конфликтующие файлы по умолчанию пропускаются.");
        }else{
            let valid=self.plan.as_ref().is_some_and(|p|p.requested_root==PathBuf::from(project.directory.trim())&&p.profile_index==index&&p.profile==project.profiles[index].name)
                &&self.planned_project_name==project.name
                &&self.plan_template.as_ref().is_some_and(|x|x==&t||project.profiles[index].environment.snapshot.as_ref().is_some_and(|s|self.effective(&project.profiles[index],s)==*x));
            if !applied{info(ui,"Сначала примените профиль; после этого подготовьте новый план.");}
            if !valid{ui.colored_label(Color32::YELLOW,"План устарел — обновите предпросмотр.");}
            self.plan_ui(ui,idle&&valid&&applied);
        }
    }
    fn preview(&mut self,ui:&egui::Ui,project:&Project,index:usize,t:Template){
        match project.root(){
            Ok(root)=>{
                self.plan=None;self.plan_template=Some(t.clone());self.planned_project_name=project.name.clone();
                let profile=project.profiles[index].name.clone();let name=project.name.clone();
                self.start(ui,"Сравнение конфигураций",move||apply::prepare(root,profile,index,t,name).map(Outcome::Plan));
            }Err(e)=>self.log=e,
        }
    }
    fn plan_ui(&mut self,ui:&mut egui::Ui,enabled:bool){
        let Some(p)=self.plan.as_mut()else{return;};
        let (create,same,conflict)=p.counts();
        ui.label(format!("{} · r{}   |   Создать: {create}   Совпадает: {same}   Проверить: {conflict}",p.template_name,p.revision));
        for w in &p.warnings{ui.colored_label(Color32::YELLOW,w);}
        egui::ScrollArea::vertical().id_salt("env_files").max_height(270.0).show(ui,|ui|{
            for(i,row)in p.rows.iter_mut().enumerate(){
                ui.horizontal_wrapped(|ui|{
                    let (label,ok)=row.status();
                    if ui.selectable_label(self.selected_file==i,&row.path).clicked(){self.selected_file=i;}
                    ui.colored_label(if ok{Color32::LIGHT_GREEN}else{Color32::YELLOW},label);
                    let prev=row.choice;
                    ui.add_enabled_ui(enabled&&row.error.is_none(),|ui|{
                        ui.push_id(("choice",i),|ui|combo(ui,"choice",&mut row.choice,&[(Choice::Skip,"Пропустить"),(Choice::Write,"Записать"),(Choice::Alternate,"Отдельная копия")]));
                    });if prev!=row.choice{self.approve_write=false;}
                });
            }
        });
        if let Some(row)=p.rows.get_mut(self.selected_file){
            heading(ui,&row.path);
            if let Some(e)=&row.error{ui.colored_label(Color32::LIGHT_RED,e);}
            ui.columns(2,|cols|{
                cols[0].label("Текущий файл");
                let mut before=row.before.clone().unwrap_or_else(||"(не существует)".into());
                cols[0].add(egui::TextEdit::multiline(&mut before).interactive(false).font(egui::TextStyle::Monospace).desired_rows(9).desired_width(f32::INFINITY));
                cols[1].label("Предложение — можно исправить");
                if cols[1].add_enabled(enabled,egui::TextEdit::multiline(&mut row.proposed).font(egui::TextStyle::Monospace).desired_rows(9).desired_width(f32::INFINITY)).changed(){self.approve_write=false;}
            });
        }
        info(ui,"Отдельная копия .dw-proposed.txt не активирует настройки. Текст JSONC/YAML требует проверки соответствующим инструментом.");
        ui.checkbox(&mut self.approve_write,"Проверил файлы, разрешаю выбранные операции. Перед заменой будет сделана резервная копия.");
        if action(ui,"Применить файлы",enabled&&self.approve_write){let plan=p.clone();self.start(ui,"Применение и резервирование",move||apply::apply(plan).map(Outcome::History));}
    }
    fn profile_page(&mut self,ui:&mut egui::Ui,project:&mut Project,index:usize,applied:bool,idle:bool){
        ui.horizontal_wrapped(|ui|{
            if action(ui,"Добавить профиль",idle){self.navigate=Some(Navigate::AddProfile);}
            if action(ui,"PATH профиля",idle){self.navigate=Some(Navigate::Path);}
            if action(ui,"Инструменты",idle){self.navigate=Some(Navigate::Tools);}
            if action(ui,"Терминал",idle&&applied){self.log=workspace::open_terminal(project,&project.profiles[index]).map(|_|"Терминал открыт.".into()).unwrap_or_else(|e|e);}
        });
        let p=&mut project.profiles[index];
        field(ui,"Имя профиля",&mut p.name);field(ui,"Рабочая папка (пусто — папка проекта)",&mut p.workdir);
        ui.checkbox(&mut p.isolated_path,"Изолированный PATH");
        field(ui,"Подключённое виртуальное окружение",&mut p.venv);
        info(ui,"Локальные значения сохраняются в приложении. Секреты задавайте в переменных сеанса задач выше.");
        multi(ui,"Локальные переменные ИМЯ=значение",&mut p.variables,4);
        field(ui,"Терминал",&mut p.terminal);multi(ui,"Аргументы терминала, по одному на строку",&mut p.terminal_args,2);
        if action(ui,"Ожидаемые порты",idle){self.navigate=Some(Navigate::Ports); }
        heading(ui,"Локальные переопределения");
        let b=&mut p.environment;
        if let Some(s)=&b.snapshot{ui.label(format!("{} · r{}",s.name,s.revision));}else{info(ui,"Шаблон не привязан.");}
        field(ui,"Каталог сборки, относительный",&mut b.build_dir);field(ui,"Генератор CMake (локальное переопределение)",&mut b.generator);field(ui,"Toolchain-файл относительно проекта",&mut b.toolchain_file);
        info(ui,"Машинные настройки SDK сохраняйте в локальных переменных профиля; они не экспортируются в шаблон.");
        if action(ui,"Отвязать шаблон",idle&&b.snapshot.is_some()){b.snapshot=None;self.clear_plan();self.log="Отвязка: локальные настройки и файлы оставлены без изменений.".into();}
        info(ui,"Изменения вступают в силу после применения профиля основной кнопкой приложения.");
        heading(ui,"Локальные задачи");
        if action(ui,"К задачам профиля",idle){self.navigate=Some(Navigate::Processes);}
        let old_source=self.source_file.clone();
        field(ui,"Исходный файл для проверок (относительно проекта)",&mut self.source_file);
        if old_source!=self.source_file{self.approve_run=false;}
        ui.horizontal_wrapped(|ui|{
            for (label,command) in [("Проверить формат","clang-format"),("Статический анализ","clang-tidy")]{
                if action(ui,label,idle&&applied&&self.approve_run){
                    let p=project.clone();let source=self.source_file.clone();
                    let dir=if p.profiles[index].environment.build_dir.is_empty(){"build".into()}else{p.profiles[index].environment.build_dir.clone()};
                    self.start(ui,label,move||operations::quality_task(&p,index,&source,command,&dir).map(Outcome::Log));
                }
            }
        });
        ui.checkbox(&mut self.approve_run,"Доверяю проекту и разрешаю запуск выбранной задачи");
    }
    fn virtual_page(&mut self,ui:&mut egui::Ui,project:&mut Project,index:usize,applied:bool,idle:bool){
        let root=project.root();
        let p=&mut project.profiles[index];heading(ui,"Python");
        ui.label(format!("Подключено: {}",if p.venv.is_empty(){"нет"}else{&p.venv}));
        let b=&mut p.environment;
        if b.venv_target.is_empty(){
            if ui.small_button("Заполнить значения по умолчанию").clicked(){
                b.venv_target=if p.venv.is_empty(){".venv".into()}else{p.venv.clone()};
                b.requirements_path="requirements-dev.txt".into();b.python_version="*".into();
            }
        }
        combo(ui,"local_manager",&mut b.manager,&[(PythonManager::Venv,"venv + pip"),(PythonManager::Uv,"uv")]);
        tools_field(ui,self.inventory.as_ref(),"python",&mut b.python_exe);
        if b.manager==PythonManager::Uv{tools_field(ui,self.inventory.as_ref(),"uv",&mut b.uv_exe);}
        field(ui,"Версия Python (*, 3.12.x, 3.12.5)",&mut b.python_version);
        field(ui,"Путь окружения (создание — новый относительный путь)",&mut b.venv_target);
        field(ui,"Requirements-файл (относительно проекта)",&mut b.requirements_path);
        info(ui,"Для пересоздания укажите новый каталог. Старые каталоги никогда не удаляются. uv sync требует pyproject.toml и uv.lock.");
        let b=b.clone();
        ui.checkbox(&mut self.approve_run,"Доверяю выбранным исполняемым файлам и зависимостям; разрешаю запуск выбранной операции");
        ui.horizontal_wrapped(|ui|{
            if action(ui,"Создать / пересоздать",idle&&applied&&self.approve_run){
                match root.clone(){Ok(root)=>{let b=b.clone();self.start(ui,"Создание окружения",move||operations::create(&root,&b.venv_target,&b.python_exe,&b.uv_exe,b.manager,&b.python_version).map(Outcome::Log));},Err(e)=>self.log=e}
            }
            if action(ui,"Проверить и пакеты",idle&&applied&&self.approve_run){
                match root.clone(){Ok(root)=>{let target=b.venv_target.clone();self.start(ui,"Проверка Python и зависимостей",move||operations::inspect(&root,&target).map(Outcome::Log));},Err(e)=>self.log=e}
            }
            if action(ui,"Синхронизировать",idle&&applied&&self.approve_run){
                match root.clone(){Ok(root)=>{let b=b.clone();self.start(ui,"Установка зависимостей",move||operations::sync(&root,&b.venv_target,&b.uv_exe,b.manager,&b.requirements_path).map(Outcome::Log));},Err(e)=>self.log=e}
            }
            if action(ui,"Подключить",idle&&applied&&self.approve_run){
                match root.clone().and_then(|r|operations::environment(&r,&b.venv_target)){
                    Ok(_)=>{p.venv=b.venv_target.clone();self.log="Окружение подключено к черновику. Примените профиль.".into();self.approve_run=false;},Err(e)=>self.log=e
                }
            }
            if action(ui,"Отсоединить",idle&&!p.venv.is_empty()){p.venv.clear();self.log="Отсоединено от черновика; каталог сохранён.".into();}
        });
        if action(ui,"Открыть терминал",idle&&applied){self.log=workspace::open_terminal(project,&project.profiles[index]).map(|_|"Терминал открыт.".into()).unwrap_or_else(|e|e);}
        if action(ui,"Найти инструменты",idle){let p=project.clone();self.start(ui,"Поиск инструментов",move||operations::scan(&p,index).map(|i|Outcome::Inventory((p.id.clone(),p.directory.clone(),p.profiles[index].clone()),i)));}
        if action(ui,"Перейти к инструментам",idle){self.navigate=Some(Navigate::Tools);}
    }
    fn code_page(&mut self,ui:&mut egui::Ui,project:&mut Project,index:usize,applied:bool,idle:bool){
        let root=project.root();
        heading(ui,"Профиль VS Code");
        let p=&mut project.profiles[index];let b=&mut p.environment;
        tools_field(ui,self.inventory.as_ref(),"code",&mut b.vscode_cli);
        let old=b.vscode_profile.clone();field(ui,"Имя профиля VS Code",&mut b.vscode_profile);
        if old!=b.vscode_profile{b.vscode_confirmed=false;}
        ui.checkbox(&mut b.vscode_confirmed,"Профиль существует или импортирован вручную; имя проверено");
        info(ui,"В VS Code: Profiles → Import Profile. Нативный .code-profile хранится в экспортированном шаблоне. Выберите code.cmd (Windows) или code (Linux/macOS).");
        let b=b.clone();
        if let Some(t)=&b.snapshot{
            heading(ui,"Расширения из подключённого шаблона");
            for e in &t.vscode.extensions{
                ui.horizontal_wrapped(|ui|{ui.label(&e.id);info(ui,if e.version.is_empty(){"любая версия"}else{&e.version});info(ui,if e.required{"обязательное"}else{"необязательное"});
                    if ui.small_button("Выбрать").clicked(){self.extension=e.id.clone();self.extension_version=e.version.clone();}});
            }
            if t.vscode.profile_source.is_empty(){info(ui,"Нативный файл профиля не включён; настройте его вручную.");}
            else{ui.label("Нативный файл хранится в снимке. Для получения используйте экспорт библиотеки.");}
        }
        let old_ext=(self.extension.clone(),self.extension_version.clone());
        field(ui,"Расширение publisher.name",&mut self.extension);
        field(ui,"Версия расширения (пусто — по умолчанию)",&mut self.extension_version);
        if old_ext!=(self.extension.clone(),self.extension_version.clone()){self.approve_run=false;}
        ui.checkbox(&mut self.approve_run,"Доверяю VS Code, подтверждаю запуск или изменение расширения выбранного профиля");
        ui.horizontal_wrapped(|ui|{
            for (label,act) in [("Открыть проект",CodeAction::Open),("Список и версии",CodeAction::List),("Установить",CodeAction::Install),("Удалить",CodeAction::Remove)]{
                if action(ui,label,idle&&applied&&self.approve_run&&b.vscode_confirmed){
                    match root.clone(){Ok(root)=>{let b=b.clone();let ext=self.extension.clone();let version=self.extension_version.clone();self.start(ui,label,move||operations::code(&root,&b.vscode_cli,&b.vscode_profile,act,&ext,&version).map(Outcome::Log));},Err(e)=>self.log=e}
                }
            }
        });
        if action(ui,"Найти CLI",idle){let p=project.clone();self.start(ui,"Поиск VS Code",move||operations::scan(&p,index).map(|i|Outcome::Inventory((p.id.clone(),p.directory.clone(),p.profiles[index].clone()),i)));}
        if !applied{info(ui,"Сохраните локальные настройки основной кнопкой применения профиля.");}
        heading(ui,"Настройки проекта");
        if action(ui,"Конфигурации .vscode",idle){self.section=Section::Templates;self.detail=Detail::Composition;if let Some(s)=b.snapshot{self.selected=s.id;}}
        info(ui,"settings.json, extensions.json, tasks.json и пользовательский launch.json применяются через предпросмотр файлов.");
        info(ui,"Нативный VS Code использует окружение своего процесса: уже запущенный редактор не обязан наследовать PATH Dev Workspace. Для точного PATH запускайте задачи или терминал через профиль Dev Workspace.");
    }
    fn history_page(&mut self,ui:&mut egui::Ui,project:&Project,idle:bool){
        ui.horizontal_wrapped(|ui|{
            if action(ui,"Найти резервные копии",idle){self.start(ui,"Чтение локальных копий",move||Ok(Outcome::Recovered(apply::recover())));}
        });
        ui.checkbox(&mut self.approve_write,"Подтверждаю восстановление выбранной записи. Более новые изменения не будут затёрты.");
        let root=project.root();let records=self.library.history.clone();
        if records.is_empty(){info(ui,"История применения пуста.");}
        for h in records{
            ui.group(|ui|{
                ui.heading(format!("{} · r{}",h.template,h.revision));ui.label(format!("{} / {}",h.root.display(),h.profile));ui.label(&h.result);
                ui.label(format!("Unix time: {} · файлов: {}",h.time,h.paths.len()));for p in &h.paths{info(ui,p);}
                if !h.backup.as_os_str().is_empty(){info(ui,&format!("Копия: {}",h.backup.display()));}
                if action(ui,"Восстановить",idle&&self.approve_write&&!h.reverted&&!h.backup.as_os_str().is_empty()){
                    match root.clone(){Ok(root)=>{let record=h.clone();self.start(ui,"Восстановление исходных файлов",move||apply::restore(record,root).map(Outcome::History));},Err(e)=>self.log=e}
                }
            });
        }
    }
}
