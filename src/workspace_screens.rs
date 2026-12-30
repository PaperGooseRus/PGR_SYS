//! Проекты, задачи, сокеты. Вызовы системных операций проходят через App/Service.
use super::*;
use crate::workspace::{PortExpectation, local_sockets};

#[derive(Clone,Copy,PartialEq,Eq)]
pub(super) enum ProjectAction {
    Discard,
    DeleteProject,
    DuplicateProject,
    NewProfile,
    CopyProfile,
    DeleteProfile,
    Terminal,
}

pub(super) struct SocketSnapshot {
    pub rows: Vec<PortRow>,
    pub identities: BTreeMap<u32,(String,u64)>,
    pub time: u64,
    pub received: Instant,
    pub partial: Option<String>,
}
impl SocketSnapshot {
    fn read()->Result<Self,String>{
        let (rows,partial)=match local_sockets(true){
            Ok(rows)=>(rows,None),
            Err(e)=>(local_sockets(false)?,Some(format!("UDP и/или часть адресов недоступны: {e}"))),
        };
        let mut system=System::new();
        system.refresh_processes(ProcessesToUpdate::All,true);
        let mut identities=BTreeMap::new();
        for row in &rows{for pid in &row.pids{
            if let Some(p)=system.process(Pid::from_u32(*pid)){
                identities.insert(*pid,(p.name().to_string_lossy().into_owned(),p.start_time()));
            }
        }}
        Ok(Self{rows,identities,time:crate::environments::model::now(),received:Instant::now(),partial})
    }
}
#[derive(Default)]
pub(super) struct Screens {
    pub project_page: usize,
    pub process_page: usize,
    pub ports_page: usize,
    pub project_action: Option<ProjectAction>,
    pub show_diff: bool,
    pub port_auto: bool,
    project_search: String,
    project_sort: bool,
    profile_name: String,
    copy_local: bool,
    action_ack: bool,
    task_search: String,
    selected_run: String,
    selected_history: String,
    log_stream: usize,
    log_query: String,
    auto_scroll: bool,
    pause: bool,
    frozen_log: String,
    stop: Option<(String,bool)>,
    stop_ack: bool,
    history_query: String,
    port_protocol: usize,
    port_family: usize,
    port_query: String,
    only_expected: bool,
    socket_index: usize,
}
impl Screens {
    pub fn reset_context(&mut self){
        self.socket_index=0;self.action_ack=false;self.project_action=None;
    }
}
fn equal(ui:&mut egui::Ui,enabled:bool,title:&str)->bool{
    ui.add_enabled(enabled,egui::Button::new(title).min_size(egui::vec2(136.0,32.0)).truncate())
        .on_disabled_hover_text("Недоступно в текущем состоянии").on_hover_text(title).clicked()
}
fn subpages(ui:&mut egui::Ui,value:&mut usize,titles:&[&str]){
    ui.horizontal_wrapped(|ui|for(i,title)in titles.iter().enumerate(){ui.selectable_value(value,i,*title);});
    ui.separator();
}
fn text_field(ui:&mut egui::Ui,title:&str,value:&mut String){
    ui.label(title);ui.add(egui::TextEdit::singleline(value).desired_width(f32::INFINITY));
}
fn mark(ui:&mut egui::Ui,ok:bool,text:&str){
    ui.colored_label(if ok{egui::Color32::from_rgb(125,194,145)}else{egui::Color32::from_rgb(234,183,95)},text);
}
fn utc_stamp(t:u64)->String{
    // Gregorian UTC, без системного локального часового пояса/новых зависимостей.
    let days=(t/86400).min(i64::MAX as u64) as i64;
    let z=days+719468;
    let era=z/146097;let doe=z-era*146097;
    let yoe=(doe-doe/1460+doe/36524-doe/146096)/365;
    let y=yoe+era*400;let doy=doe-(365*yoe+yoe/4-yoe/100);
    let mp=(5*doy+2)/153;let d=doy-(153*mp+2)/5+1;
    let m=mp+if mp<10{3}else{-9};let year=y+if m<=2{1}else{0};
    format!("{year:04}-{m:02}-{d:02} {:02}:{:02}:{:02} UTC",(t/3600)%24,(t/60)%60,t%60)
}

impl App {
    pub(super) fn project_page(&mut self,ui:&mut egui::Ui,frame:&mut eframe::Frame){
        ui.heading("Проект");
        subpages(ui,&mut self.screens.project_page,&["Обзор","Проекты","Профили"]);
        let height=ui.available_height().max(200.0);
        if ui.available_width()>=780.0{
            let width=(ui.available_width()*0.27).clamp(200.0,300.0);
            ui.horizontal_top(|ui|{
                ui.allocate_ui_with_layout(egui::vec2(width,height),egui::Layout::top_down(egui::Align::Min),|ui|{
                    ui.set_max_width(width);self.project_list(ui);
                });
                ui.separator();
                ui.vertical(|ui|{egui::ScrollArea::vertical().id_salt("project_detail").auto_shrink([false,false]).max_height(height).show(ui,|ui|self.project_detail(ui,frame));});
            });
        }else{
            egui::ScrollArea::vertical().id_salt("project_compact").show(ui,|ui|{
                egui::CollapsingHeader::new("Реестр проектов").default_open(self.screens.project_page==1).show(ui,|ui|self.project_list(ui));
                self.project_detail(ui,frame);
            });
        }
    }
    fn project_list(&mut self,ui:&mut egui::Ui){
        ui.strong("Реестр проектов");
        ui.add(egui::TextEdit::singleline(&mut self.screens.project_search).hint_text("Поиск по имени или пути").desired_width(f32::INFINITY));
        ui.checkbox(&mut self.screens.project_sort,"Сортировать по имени");
        let q=self.screens.project_search.to_lowercase();
        let mut list:Vec<_>=self.projects.iter().enumerate().filter(|(_,p)|format!("{} {}",p.name,p.directory).to_lowercase().contains(&q)).collect();
        if self.screens.project_sort{list.sort_by_key(|(_,p)|p.name.to_lowercase());}
        let mut next=None;
        egui::ScrollArea::vertical().id_salt("project_registry_list").max_height((ui.available_height()-170.0).clamp(130.0,600.0)).show(ui,|ui|{
            if self.projects.len()==1&&self.staged.is_some(){ui.small("Нет сохранённых проектов.");}
            for (i,p) in list{
                ui.group(|ui|{
                    if ui.selectable_label(i==self.selected,label(&p.name,"Новая запись")).clicked(){next=Some(i);}
                    ui.small(if p.directory.is_empty(){"Корень не задан"}else{&p.directory});
                    let caption=if self.staged==Some(i){"Черновик"}else if p.root().is_ok(){"Доступен"}else{"Папка недоступна"};
                    mark(ui,p.root().is_ok(),caption);ui.small(format!("Профилей: {}",p.profiles.len()));
                });
            }
        });
        if let Some(i)=next{self.request_project(i);}
        let ready=!self.read_only()&&!self.dirty()&&self.settings_ui.job.is_none();
        ui.horizontal_wrapped(|ui|{
            if equal(ui,ready,"Новый проект"){self.stage_project(Project::new());}
            if equal(ui,ready&&self.staged.is_none(),"Копировать"){self.screens.project_action=Some(ProjectAction::DuplicateProject);}
            if equal(ui,ready&&self.staged.is_none(),"Удалить запись"){self.screens.action_ack=false;self.screens.project_action=Some(ProjectAction::DeleteProject);}
            if equal(ui,self.draft.root().is_ok(),"Открыть папку"){self.status=report(open_folder(&self.draft),"Запрос открытия папки отправлен.");}
        });
    }
    fn project_detail(&mut self,ui:&mut egui::Ui,_frame:&mut eframe::Frame){
        let readonly=self.read_only();
        if self.screens.project_page!=2{
            ui.group(|ui|{
                ui.strong("Паспорт проекта");
                ui.add_enabled_ui(!readonly,|ui|{
                    text_field(ui,"Название",&mut self.draft.name);
                    text_field(ui,"Абсолютная корневая папка",&mut self.draft.directory);
                    text_field(ui,"Стек / категория",&mut self.draft.stack);
                    ui.label("Описание");ui.text_edit_multiline(&mut self.draft.description);
                });
                match self.draft.root(){Ok(_)=>mark(ui,true,"Корневая папка доступна"),Err(_)=>mark(ui,false,"Корень не задан или недоступен. Команды заблокированы.")}
                ui.small(format!("ID {} · rev {}",self.draft.id,self.draft.revision));
            });
        }
        if self.screens.project_page==0{
            self.project_quick(ui);
            let root=self.draft.root();let profile=&self.draft.profiles[self.profile];
            let work=root.as_ref().is_ok_and(|r|r.join(profile.workdir.trim()).is_dir());
            let path=root.as_ref().ok().and_then(|r|Resolver::new(r,profile).ok()).is_some();
            let req=self.tools.readiness(&self.draft,self.profile);
            let venv=if profile.venv.trim().is_empty(){"Не подключено"}else if root.as_ref().is_ok_and(|r|r.join(&profile.venv).join("pyvenv.cfg").is_file()){"Структура найдена"}else{"Не найдено"};
            let ready=[
                ("Рабочая папка",if work{"Доступна"}else{"Недоступна"},Tab::Environments,work),
                ("Итоговый PATH",if path{"Разрешён"}else{"Ошибка или не проверен"},Tab::Path,path),
                ("Инструменты",req.as_str(),Tab::Tools,false),
                ("Python / VS Code",venv,Tab::Environments,false),
                ("Файлы шаблона",if profile.environment.snapshot.is_some(){"Проверьте план файлов"}else{"Шаблон не привязан"},Tab::Environments,false),
                ("Задачи и порты","Проверить актуальные данные",Tab::Ports,false),
            ];
            ui.separator();ui.strong("Готовность выбранного профиля");
            for (title,status,tab,good) in ready{
                ui.group(|ui|ui.horizontal_wrapped(|ui|{
                    ui.strong(title);mark(ui,good,status);
                    if ui.small_button("Открыть").clicked(){self.tab=tab;if tab==Tab::Path{self.path_page=PathPage::Effective;}}
                }));
            }
        }
        if self.screens.project_page!=1{self.profile_table(ui);}
        if self.screens.project_page==1{
            ui.separator();ui.strong("Переносимый паспорт проекта · RON");
            ui.small("Исходники, абсолютный SDK, venv, реестр, локальные значения, доверие и raw overrides исключаются. Проверьте содержимое перед передачей.");
            text_field(ui,"Абсолютный путь файла",&mut self.settings_ui.project_path);
            let idle=self.settings_ui.job.is_none()&&!readonly;
            ui.horizontal_wrapped(|ui|{
                if equal(ui,idle&&self.applied(),"Экспорт паспорта"){self.start_project_export();}
                if equal(ui,idle&&!self.dirty(),"Импорт паспорта"){self.start_project_import();}
            });
            if let Some(p)=self.settings_ui.import_project.as_ref(){
                ui.group(|ui|{
                    ui.strong(format!("Предпросмотр импорта: {}",p.name));
                    ui.label(format!("{} профилей; будет создана новая запись, корень не задан.",p.profiles.len()));
                    for pr in &p.profiles{ui.label(format!("{} · {} задач · {} требований",pr.name,pr.tasks.len(),pr.requirements.len()));}
                });
                ui.horizontal_wrapped(|ui|{
                    if equal(ui,!self.dirty()&&!readonly,"Создать черновик"){
                        if let Some(p)=self.settings_ui.import_project.take(){self.stage_project(p);}
                    }
                    if equal(ui,true,"Отмена"){self.settings_ui.import_project=None;}
                });
            }
        }
    }
    fn project_quick(&mut self,ui:&mut egui::Ui){
        ui.separator();ui.strong("Быстрые действия");
        ui.horizontal_wrapped(|ui|{
            if equal(ui,self.draft.root().is_ok(),"Открыть папку"){self.status=report(open_folder(&self.draft),"Запрос открывания папки отправлен.");}
            if equal(ui,self.applied(),"Терминал"){self.screens.action_ack=false;self.screens.project_action=Some(ProjectAction::Terminal);}
            if equal(ui,true,"VS Code"){self.environments.go_code();self.tab=Tab::Environments;}
            if equal(ui,true,"К задачам"){self.screens.process_page=0;self.tab=Tab::Processes;}
            if equal(ui,self.applied(),"Предпросмотр запуска"){self.prepare_current_launch();}
        });
    }
    fn profile_table(&mut self,ui:&mut egui::Ui){
        ui.separator();ui.strong("Профили проекта");
        let mut next=None;
        egui::ScrollArea::horizontal().id_salt("profile_table_scroll").show(ui,|ui|{
            egui::Grid::new("profiles_table").striped(true).show(ui,|ui|{
                for x in ["Имя","Назначение","Шаблон / ревизия","venv","Требования","Состояние"]{ui.strong(x);}ui.end_row();
                for(i,p)in self.draft.profiles.iter().enumerate(){
                    if ui.selectable_label(i==self.profile,&p.name).clicked(){next=Some(i);}
                    ui.label(&p.purpose);
                    ui.label(p.environment.snapshot.as_ref().map(|t|format!("{} · r{}",t.name,t.revision)).unwrap_or_else(||"—".into()));
                    ui.label(if p.venv.is_empty(){"—"}else{&p.venv});
                    ui.label(p.requirements.len().to_string());ui.label(if p.id==self.draft.profiles[self.profile].id&&self.dirty(){"Черновик"}else{"Не проверено"});ui.end_row();
                }
            });
        });
        if let Some(i)=next{self.use_profile(i);}
        let can_edit=!self.read_only();
        let p=&mut self.draft.profiles[self.profile];
        ui.add_enabled_ui(can_edit,|ui|{
            text_field(ui,"Название выбранного профиля",&mut p.name);text_field(ui,"Назначение",&mut p.purpose);
        });
        ui.horizontal_wrapped(|ui|{
            if equal(ui,can_edit,"Создать"){self.screens.profile_name.clear();self.screens.project_action=Some(ProjectAction::NewProfile);}
            if equal(ui,can_edit,"Копировать"){self.screens.profile_name=format!("{} — копия",self.draft.profiles[self.profile].name);self.screens.copy_local=false;self.screens.project_action=Some(ProjectAction::CopyProfile);}
            if equal(ui,can_edit&&self.profile>0,"Выше"){self.draft.profiles.swap(self.profile,self.profile-1);self.profile-=1;self.task=0;}
            if equal(ui,can_edit&&self.profile+1<self.draft.profiles.len(),"Ниже"){self.draft.profiles.swap(self.profile,self.profile+1);self.profile+=1;self.task=0;}
            if equal(ui,can_edit&&self.draft.profiles.len()>1,"Удалить"){self.screens.action_ack=false;self.screens.project_action=Some(ProjectAction::DeleteProfile);}
            if equal(ui,true,"Настроить профиль"){self.environments.go_profile();self.tab=Tab::Environments;}
        });
    }

    pub(super) fn show_project_dialogs(&mut self,ctx:&egui::Context,frame:&mut eframe::Frame){
        if self.screens.show_diff{
            let mut open=true;
            egui::Window::new("Изменения черновика").open(&mut open).collapsible(false).show(ctx,|ui|{
                for zone in state::changed_areas(&self.projects[self.selected],&self.draft){ui.label(zone);}
                ui.small("Применение не выполняет запись реестра, установку пакетов или генерацию файлов.");
            });
            self.screens.show_diff=open;
        }
        if let Some(id)=self.pending_switch.clone(){
            let mut mode=0;
            egui::Window::new("Несохранённые изменения").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER,egui::Vec2::ZERO).show(ctx,|ui|{
                ui.label("Перед сменой проекта примените или отмените общий черновик.");
                ui.horizontal_wrapped(|ui|{if equal(ui,!self.read_only(),"Применить"){mode=1;}if equal(ui,true,"Отменить черновик"){mode=2;}if equal(ui,true,"Остаться"){mode=3;}});
            });
            if mode==1&&self.apply_draft(frame)||mode==2{
                if mode==2{self.discard_draft();}
                if let Some(i)=self.projects.iter().position(|p|p.id==id){self.choose_project(i);}
                self.pending_switch=None;
            }else if mode==3{self.pending_switch=None;}
        }
        if let Some(action)=self.screens.project_action{
            let title=match action{ProjectAction::Discard=>"Отмена черновика",ProjectAction::DeleteProject=>"Удаление записи проекта",ProjectAction::DuplicateProject=>"Копирование проекта",ProjectAction::NewProfile=>"Новый профиль",ProjectAction::CopyProfile=>"Копирование профиля",ProjectAction::DeleteProfile=>"Удаление профиля",ProjectAction::Terminal=>"Подтвердить терминал"};
            let mut confirm=false;let mut cancel=false;
            egui::Window::new(title).collapsible(false).anchor(egui::Align2::CENTER_CENTER,egui::Vec2::ZERO).show(ctx,|ui|{
                match action {
                    ProjectAction::Discard=>{ui.label("Вернуть сохранённый снимок. Внешние изменения не откатятся.");}
                    ProjectAction::DeleteProject|ProjectAction::DeleteProfile=>{
                        ui.label("Удаляется только запись в Dev Workspace. Каталоги, файлы, SDK, venv и история не удаляются.");
                        ui.checkbox(&mut self.screens.action_ack,"Подтверждаю удаление записи");
                    }
                    ProjectAction::DuplicateProject=>{ui.label("Новый ID, переносимые профили. Локальные пути, venv, переменные, pins, доверие и ожидания портов исключаются.");}
                    ProjectAction::NewProfile|ProjectAction::CopyProfile=>{
                        text_field(ui,"Имя нового профиля",&mut self.screens.profile_name);
                        if action==ProjectAction::CopyProfile{ui.checkbox(&mut self.screens.copy_local,"Копировать также локальные настройки этого проекта");}
                    }
                    ProjectAction::Terminal=>{
                        ui.label(format!("{} / {}",self.draft.name,self.draft.profiles[self.profile].name));ui.monospace(&self.draft.directory);
                        let p=&self.draft.profiles[self.profile];
                        ui.label(if p.terminal.is_empty(){"Штатный терминал ОС"}else{&p.terminal});
                        ui.small("Применяется сохранённый PATH. Уже запущенный терминал может иметь другой PATH.");
                        ui.checkbox(&mut self.screens.action_ack,"Доверяю программе терминала и подтверждаю запуск");
                    }
                }
                let needs_ack=matches!(action,ProjectAction::DeleteProject|ProjectAction::DeleteProfile|ProjectAction::Terminal);
                ui.horizontal_wrapped(|ui|{
                    if equal(ui,!needs_ack||self.screens.action_ack,"Подтвердить"){confirm=true;}
                    if equal(ui,true,"Отмена"){cancel=true;}
                });
            });
            if cancel{self.screens.project_action=None;self.screens.action_ack=false;}
            if confirm{self.handle_project_action(action,frame);self.screens.project_action=None;self.screens.action_ack=false;}
        }
        if self.exit_requested{
            let mut mode=0;
            let busy=!self.service.active.is_empty()||self.tools.busy()||self.environments.busy()||self.settings_ui.job.is_some();
            egui::Window::new("Закрытие Dev Workspace").collapsible(false).anchor(egui::Align2::CENTER_CENTER,egui::Vec2::ZERO).show(ctx,|ui|{
                if busy{ui.label("Есть активные операции. Завершите или остановите их в соответствующей вкладке.");}
                else{ui.label("Есть несохранённый черновик. Что сделать перед закрытием?");}
                ui.horizontal_wrapped(|ui|{
                    if equal(ui,!busy&&!self.read_only(),"Применить и выйти"){mode=1;}
                    if equal(ui,!busy,"Отменить и выйти"){mode=2;}
                    if equal(ui,true,"Остаться"){mode=3;}
                });
            });
            if mode==3{self.exit_requested=false;}
            if mode==2||mode==1&&self.apply_draft(frame){
                if mode==2{self.discard_draft();}
                self.allow_exit=true;self.exit_requested=false;ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
    fn handle_project_action(&mut self,action:ProjectAction,frame:&mut eframe::Frame){
        if action==ProjectAction::Discard{self.discard_draft();return;}
        if self.read_only(){return;}
        match action{
            ProjectAction::DuplicateProject=>{
                if !self.applied(){return;}let p=state::duplicate_project(&self.draft);self.stage_project(p);
            }
            ProjectAction::DeleteProject=>{
                if !self.applied()||self.service.active.iter().any(|a|a.record.project_id==self.draft.id)||self.tools.busy()||self.environments.busy(){
                    self.status="Сначала сохраните/отмените черновик и завершите операции проекта.".into();return;
                }
                let mut next=self.projects.clone();next.remove(self.selected);
                match state::save(frame,SETTINGS_KEY,&next){
                    Ok(())=>{self.projects=next;self.staged=None;
                        if self.projects.is_empty(){self.projects.push(Project::new());self.staged=Some(0);}
                        self.choose_project(self.selected.min(self.projects.len()-1));self.status="Удалена только запись проекта.".into();}
                    Err(e)=>self.status=e,
                }
            }
            ProjectAction::NewProfile|ProjectAction::CopyProfile=>{
                let name=self.screens.profile_name.trim();
                if name.is_empty()||self.draft.profiles.iter().any(|p|p.name.eq_ignore_ascii_case(name)){self.status="Укажите уникальное непустое имя профиля.".into();return;}
                let mut p=if action==ProjectAction::CopyProfile{state::duplicate_profile(&self.draft.profiles[self.profile],self.screens.copy_local)}else{Profile::named(name)};
                p.name=name.into();p.tasks.truncate(500);self.draft.profiles.push(p);self.profile=self.draft.profiles.len()-1;self.task=0;self.plan=None;
            }
            ProjectAction::DeleteProfile=>{
                let id=&self.draft.profiles[self.profile].id;
                if self.draft.profiles.len()<=1||self.service.active.iter().any(|a|a.record.profile_id.as_str()==id.as_str()&&a.record.project_id==self.draft.id){
                    self.status="Нельзя удалить последний или активный профиль.".into();return;
                }
                self.draft.profiles.remove(self.profile);self.profile=self.profile.min(self.draft.profiles.len()-1);self.task=0;
            }
            ProjectAction::Terminal=>{
                if !self.applied(){self.status="Сначала примените профиль.".into();return;}
                let p=&self.projects[self.selected];self.status=report(open_terminal(p,&p.profiles[self.profile]),"Запуск терминала запрошен.");
                self.record("Терминал","Запрошено","Штатный запуск с сохранённым профилем.");
            }
            ProjectAction::Discard=>{}
        }
    }

    pub(super) fn clear_session_input(&mut self){
        #[cfg(windows)] { use zeroize::Zeroize; self.session_value.zeroize(); }
        self.session_value.clear();self.session_name.clear();
    }
    pub(super) fn session_ui(&mut self,ui:&mut egui::Ui){
        let key=(self.draft.id.clone(),self.draft.profiles[self.profile].id.clone());
        let count=self.session_vars.get(&key).map_or(0,Vec::len);
        egui::CollapsingHeader::new(format!("Переменные сеанса задач ({count}) — не сохраняются")).show(ui,|ui|{
            ui.small("Значения скрыты; передаются только новому запуску задачи. После перезапуска приложения их нет.");
            let mut drop_name=None;
            if let Some(vars)=self.session_vars.get(&key){
                for (name,_) in vars{ui.horizontal(|ui|{ui.label(name);ui.label("••••••");if ui.small_button("Удалить").clicked(){drop_name=Some(name.clone());}});}
            }
            if let Some(name)=drop_name {
                if let Some(vars)=self.session_vars.get_mut(&key){vars.retain(|(n,_)|n!=&name);}
                self.plan=None;self.plan_ack=false;
            }
            ui.horizontal_wrapped(|ui|{
                ui.add(egui::TextEdit::singleline(&mut self.session_name).hint_text("ИМЯ"));
                ui.add(egui::TextEdit::singleline(&mut self.session_value).password(true).hint_text("Значение"));
                if equal(ui,!self.read_only()&&count<100,"Добавить / заменить"){
                    let name=self.session_name.trim().to_owned();
                    let value=self.session_value.clone();
                    let mut cmd=std::process::Command::new("unused");
                    if name.is_empty()||!name.chars().all(|c|c.is_ascii_alphanumeric()||c=='_')||value.contains(['\r','\n','\0']) {
                        self.status="Введите допустимое имя и однострочное значение.".into();
                    }else if let Err(e)=crate::workspace::add_variables(&mut cmd,&format!("{name}={value}")){self.status=e;}
                    else{
                        let vars=self.session_vars.entry(key.clone()).or_default();
                        vars.retain(|(n,_)|!n.eq_ignore_ascii_case(&name));vars.push((name,value));
                        self.plan=None;self.plan_ack=false;self.clear_session_input();
                    }
                }
                if equal(ui,count>0,"Очистить сеанс"){self.session_vars.remove(&key);self.plan=None;self.plan_ack=false;self.clear_session_input();}
            });
        });
    }
    pub(super) fn prepare_current_launch(&mut self){
        if !self.applied()||self.tools.busy()||self.environments.busy(){self.status="Примените профиль и завершите конфликтующие операции.".into();return;}
        let p=&self.projects[self.selected];
        let vars=self.session_vars.get(&(p.id.clone(),p.profiles[self.profile].id.clone())).map(Vec::as_slice).unwrap_or(&[]);
        match LaunchPlan::build(p,self.profile,self.task).and_then(|plan|plan.with_session(vars)){
            Ok(plan)=>{self.plan=Some(plan);self.plan_ack=false;}
            Err(e)=>self.status=e,
        }
    }
    pub(super) fn processes_page(&mut self,ui:&mut egui::Ui){
        ui.heading("Процессы");
        subpages(ui,&mut self.screens.process_page,&["Задачи","Активные","История"]);
        egui::ScrollArea::vertical().id_salt("process_page").auto_shrink([false,false]).show(ui,|ui|match self.screens.process_page{
            0=>self.task_editor(ui),
            1=>self.active_runs(ui),
            _=>self.run_history(ui),
        });
    }
    fn task_editor(&mut self,ui:&mut egui::Ui){
        let can_edit=!self.read_only();
        let profile=&mut self.draft.profiles[self.profile];
        let tasks=&mut profile.tasks;
        if tasks.is_empty(){tasks.push(Task::fresh("Основная задача"));}
        self.task=self.task.min(tasks.len()-1);
        let q=self.screens.task_search.to_lowercase();
        ui.horizontal_wrapped(|ui|{
            ui.add(egui::TextEdit::singleline(&mut self.screens.task_search).hint_text("Задача, команда или группа"));
            if equal(ui,can_edit,"Добавить задачу"){tasks.push(Task::fresh(&format!("Задача {}",tasks.len()+1)));self.task=tasks.len()-1;}
            if equal(ui,can_edit,"Копировать"){let mut t=tasks[self.task].clone();t.name.push_str(" — копия");t.id=crate::environments::model::unique_id();tasks.push(t);self.task=tasks.len()-1;}
            if equal(ui,can_edit&&tasks.len()>1,"Удалить задачу"){
                let id=tasks.remove(self.task).id;self.task=self.task.min(tasks.len()-1);
                // Исправить только ссылки черновика, не трогать активные RunId.
                for e in &mut profile.port_expectations{if e.task_id==id{e.task_id.clear();}}
            }
        });
        // Список и инспектор независимы, при узком окне — список выше.
        let tasks=&self.draft.profiles[self.profile].tasks;
        let mut selected=self.task;
        egui::ScrollArea::vertical().id_salt("task_list").max_height(155.0).show(ui,|ui|{
            for(i,t)in tasks.iter().enumerate(){
                if format!("{} {} {}",t.name,t.program,t.group).to_lowercase().contains(&q){
                    if ui.selectable_label(i==selected,format!("{} · {} — {}",t.group,t.name,t.program)).clicked(){selected=i;}
                }
            }
        });
        self.task=selected;
        ui.separator();let task=&mut self.draft.profiles[self.profile].tasks[self.task];
        ui.add_enabled_ui(can_edit,|ui|{
            text_field(ui,"Название",&mut task.name);
            egui::ComboBox::from_id_salt("task_group").selected_text(&task.group).show_ui(ui,|ui|{
                for group in ["Build","Test","Docs","Custom"]{ui.selectable_value(&mut task.group,group.into(),group);}
            });
            text_field(ui,"Команда или абсолютный exe",&mut task.program);
            ui.label("Аргументы — одно значение на строку (без shell)");ui.add(egui::TextEdit::multiline(&mut task.args).desired_width(f32::INFINITY).desired_rows(5).font(egui::TextStyle::Monospace));
            ui.checkbox(&mut task.empty_argument,"Строка \"\" означает пустой аргумент");
            text_field(ui,"Рабочая папка (пусто — наследуется)",&mut task.workdir);
            ui.collapsing("Дополнительные переменные задачи",|ui|{ui.small("ИМЯ=значение. Локальные значения сохраняются в настройках; не вводите секреты.");ui.text_edit_multiline(&mut task.variables);});
            if !task.provenance.is_empty(){ui.small(format!("Источник: {}",task.provenance));}
        });
        self.session_ui(ui);
        ui.small("Исполняется только сохранённая задача. Каждый запуск требует нового подтверждения.");
        if equal(ui,self.applied(),"Предпросмотр запуска"){self.prepare_current_launch();}
    }
    pub(super) fn show_launch_dialog(&mut self,ctx:&egui::Context){
        let mut launch=false;let mut cancel=false;
        if let Some(p)=&self.plan{
            // Проверки всего App выполняются до заимствования флага подтверждения.
            // Замыкание окна работает только с планом и нужными полями.
            let conflict=self.service.conflict(p);
            let can_launch=!self.dirty()&&!self.read_only()&&!conflict
                &&!self.tools.busy()&&!self.environments.busy();
            let projects=&self.projects;
            let plan_ack=&mut self.plan_ack;
            egui::Window::new("Что будет запущено").default_width(620.0).collapsible(false).anchor(egui::Align2::CENTER_CENTER,egui::Vec2::ZERO).show(ctx,|ui|{
                ui.strong(format!("{} / {} · rev {} · {}",p.record.project_name,p.record.profile_name,p.record.revision,p.record.task_name));
                egui::ScrollArea::vertical().max_height(360.0).show(ui,|ui|{
                    ui.label("Исполняемый файл");ui.monospace(p.exe.display().to_string());
                    ui.label("argv (значения переменных маскированы)");
                    for(i,arg) in p.args.iter().enumerate(){ui.monospace(format!("{i}: {:?}",state::redact(&p.redact_session(&arg.to_string_lossy()),projects)));}
                    ui.label("Рабочая папка");ui.monospace(p.cwd.display().to_string());
                    ui.label("Итоговый PATH");ui.monospace(p.path.to_string_lossy());
                    ui.label(format!("venv: {}",p.venv));ui.label(format!("Переменные: {} (значения скрыты)",p.variable_names.join(", ")));
                    ui.small(format!("Блокируемый ресурс: {}",p.resource.display()));
                    if conflict{mark(ui,false,"Ресурс занят активной задачей.");}
                });
                ui.checkbox(&mut *plan_ack,"Проверил файл, источник, argv и рабочую папку. Подтверждаю запуск.");
                ui.horizontal_wrapped(|ui|{
                    if equal(ui,*plan_ack&&can_launch,"Запустить"){launch=true;}
                    if equal(ui,true,"Отмена"){cancel=true;}
                });
            });
        }
        if cancel{self.plan=None;self.plan_ack=false;}
        if launch{
            if let Some(plan)=self.plan.take(){
                match self.service.launch(plan,&self.projects,&self.settings){
                    Ok(id)=>{self.screens.selected_run=id;self.screens.process_page=1;self.tab=Tab::Processes;self.status="Задача запущена.".into();self.record("Задача","Запущена","Создан новый RunId.");}
                    Err(e)=>{self.status=e;self.record("Задача","Ошибка","Запуск не состоялся.");}
                }
            }
            self.plan_ack=false;
        }
        self.stop_dialog(ctx);
    }
    fn active_runs(&mut self,ui:&mut egui::Ui){
        if self.service.active.is_empty(){ui.label("Нет активных запусков.");return;}
        let mut selected=self.screens.selected_run.clone();
        egui::ScrollArea::horizontal().id_salt("runs_horizontal").show(ui,|ui|{
            egui::Grid::new("run_grid").striped(true).show(ui,|ui|{
                for t in ["Задача","Проект / профиль","PID","Статус","Время"]{ui.strong(t);}ui.end_row();
                for a in &self.service.active{
                    if ui.selectable_label(a.record.id==selected,&a.record.task_name).clicked(){selected=a.record.id.clone();}
                    ui.label(format!("{} / {}",a.record.project_name,a.record.profile_name));ui.label(a.record.pid.to_string());
                    ui.label(&a.record.result);ui.label(format!("{:.1} с",a.duration() as f64/1000.));ui.end_row();
                }
            });
        });
        if !self.service.active.iter().any(|a|a.record.id==selected){selected=self.service.active[0].record.id.clone();}
        if selected!=self.screens.selected_run{self.screens.pause=false;self.screens.frozen_log.clear();}
        self.screens.selected_run=selected.clone();
        let Some(a)=self.service.active.iter().find(|a|a.record.id==selected)else{return;};
        ui.separator();ui.strong(format!("Run {} · rev {}",a.record.id,a.record.revision));
        ui.horizontal_wrapped(|ui|{
            if equal(ui,cfg!(unix),"Мягкая остановка"){self.screens.stop=Some((selected.clone(),false));self.screens.stop_ack=false;}
            if equal(ui,true,a.running.stop_label()){self.screens.stop=Some((selected.clone(),true));self.screens.stop_ack=false;}
            ui.label(runs::Service::metrics(a,&self.system));
        });
        if !a.cpu.is_empty(){
            let (r,_)=ui.allocate_exact_size(egui::vec2(ui.available_width().min(480.),54.),egui::Sense::hover());
            let count=a.cpu.len().max(2);let max=a.cpu.iter().copied().fold(100.0_f32,f32::max);
            let points=a.cpu.iter().enumerate().map(|(i,x)|egui::pos2(r.left()+r.width()*i as f32/(count-1)as f32,r.bottom()-r.height()*(*x/max).clamp(0.,1.))).collect::<Vec<_>>();
            if points.len()>1{ui.painter().line(points,egui::Stroke::new(1.5_f32,egui::Color32::LIGHT_BLUE));}
            ui.small("История CPU основного процесса · фактические выборки");
        }
        ui.collapsing("Дерево процессов (снимок ОС)",|ui|{
            if a.record.creation.is_none(){ui.label("Идентичность основного процесса не подтверждена.");}
            else{for(pid,depth)in process_tree(&self.system,Pid::from_u32(a.record.pid)){
                if let Some(p)=self.system.process(pid){ui.label(format!("{}{} · PID {} · старт {} · {:.1} MiB",
                    "  ".repeat(depth),p.name().to_string_lossy(),pid,p.start_time(),p.memory()as f64/MIB));}
            }}
            ui.small("Представление дерева не предоставляет действия остановки по PID.");
        });
        ui.separator();ui.strong("Вывод задачи");
        ui.horizontal_wrapped(|ui|{
            egui::ComboBox::from_id_salt("stream").selected_text(["Все потоки","stdout","stderr"][self.screens.log_stream]).show_ui(ui,|ui|{
                for(i,s)in ["Все потоки","stdout","stderr"].iter().enumerate(){ui.selectable_value(&mut self.screens.log_stream,i,*s);}
            });
            ui.text_edit_singleline(&mut self.screens.log_query);
            ui.checkbox(&mut self.screens.auto_scroll,"Автопрокрутка");
            if ui.checkbox(&mut self.screens.pause,"Пауза экрана").changed()&&self.screens.pause{
                self.screens.frozen_log=a.redact_output(&a.running.output_channel(["all","stdout","stderr"][self.screens.log_stream]));
            }
        });
        let log=if self.screens.pause{self.screens.frozen_log.clone()}else{a.running.output_channel(["all","stdout","stderr"][self.screens.log_stream])};
        let log=state::redact(&a.redact_output(&log),&self.projects);let q=self.screens.log_query.to_lowercase();
        let shown=log.lines().filter(|line|line.to_lowercase().contains(&q)).collect::<Vec<_>>().join("\n");
        ui.horizontal_wrapped(|ui|{
            if equal(ui,true,"Копировать вывод"){ui.ctx().copy_text(shown.clone());}
            if equal(ui,true,"Экспорт вывода"){self.settings_ui.export_log=Some(shown.clone());}
            ui.small("Неизвестные секреты могут присутствовать в stdout/stderr. Проверьте перед экспортом.");
        });
        egui::ScrollArea::vertical().id_salt("run_output").max_height(290.0).stick_to_bottom(self.screens.auto_scroll&&!self.screens.pause).show(ui,|ui|{ui.monospace(shown);});
    }
    fn stop_dialog(&mut self,ctx:&egui::Context){
        if let Some((id,force))=self.screens.stop.clone(){
            let mut accept=false;let mut cancel=false;
            egui::Window::new("Остановка собственной задачи").collapsible(false).anchor(egui::Align2::CENTER_CENTER,egui::Vec2::ZERO).show(ctx,|ui|{
                ui.label(format!("Run {id}"));
                ui.label(if force{"Принудительное завершение: управляемая группа/job либо основной процесс. Данные могут не сохраниться."}else{"Мягкое завершение группы (SIGTERM)."});
                ui.checkbox(&mut self.screens.stop_ack,"Подтверждаю остановку выбранной задачи");
                ui.horizontal(|ui|{if equal(ui,self.screens.stop_ack,"Остановить"){accept=true;}if equal(ui,true,"Отмена"){cancel=true;}});
            });
            if accept {
                self.status=report(self.service.stop(&id,force),"Остановка запрошена; ждём фактический выход процесса.");self.screens.stop=None;
            }else if cancel{self.screens.stop=None;}
        }
    }
    fn run_history(&mut self,ui:&mut egui::Ui){
        ui.add(egui::TextEdit::singleline(&mut self.screens.history_query).hint_text("Фильтр проекта, задачи, результата"));
        let q=self.screens.history_query.to_lowercase();
        let mut chosen=self.screens.selected_history.clone();
        egui::ScrollArea::horizontal().show(ui,|ui|{
            egui::Grid::new("history_runs").striped(true).show(ui,|ui|{
                for x in ["Время UTC","Задача","Проект / профиль","Ревизия","Код","Результат"]{ui.strong(x);}ui.end_row();
                for r in &self.service.history{
                    if !format!("{} {} {} {}",r.task_name,r.project_name,r.profile_name,r.result).to_lowercase().contains(&q){continue;}
                    ui.label(utc_stamp(r.time));if ui.selectable_label(chosen==r.id,&r.task_name).clicked(){chosen=r.id.clone();}
                    ui.label(format!("{} / {}",r.project_name,r.profile_name));ui.label(r.revision.to_string());
                    ui.label(r.code.map(|x|x.to_string()).unwrap_or_else(||"—".into()));ui.label(&r.result);ui.end_row();
                }
            });
        });
        self.screens.selected_history=chosen;
        let Some(r)=self.service.history.iter().find(|r|r.id==self.screens.selected_history).cloned()else{return;};
        ui.separator();ui.strong(format!("Run {}",r.id));ui.monospace(&r.executable);ui.label(&r.working_directory);
        ui.label(format!("Длительность: {:.3} с · код {:?}",r.duration_ms as f64/1000.,r.code));
        let current=self.projects.iter().find(|p|p.id==r.project_id).and_then(|p|{
            let pi=p.profiles.iter().position(|profile|profile.id==r.profile_id)?;
            let ti=p.profiles[pi].tasks.iter().position(|t|t.id==r.task_id)?;
            Some((p,pi,ti))
        });
        if let Some((p,pi,_))=current{ui.label(format!("Исходная ревизия {} → текущая {}",r.revision,p.profiles[pi].revision));}
        else{mark(ui,false,"Исходный проект, профиль или задача больше не зарегистрированы.");}
        if equal(ui,current.is_some()&&!self.dirty()&&!self.read_only(),"Подготовить повтор"){
            if let Some((p,pi,ti))=current{
                let vars=self.session_vars.get(&(p.id.clone(),p.profiles[pi].id.clone())).map(Vec::as_slice).unwrap_or(&[]);
                match LaunchPlan::build(p,pi,ti).and_then(|plan|plan.with_session(vars)){Ok(plan)=>{self.plan=Some(plan);self.plan_ack=false;},Err(e)=>self.status=e}
            }
        }
        ui.horizontal_wrapped(|ui|{
            if equal(ui,true,"Копировать"){ui.ctx().copy_text(r.output.clone());}
            if equal(ui,true,"Экспорт лога"){self.settings_ui.export_log=Some(r.output.clone());}
        });
        egui::ScrollArea::vertical().max_height(260.0).show(ui,|ui|{ui.monospace(&r.output);});
    }

    pub(super) fn refresh_ports(&mut self){if self.port_rx.is_none(){self.port_rx=Some(background(SocketSnapshot::read));self.port_refresh=Instant::now();}}
    pub(super) fn ports_page(&mut self,ui:&mut egui::Ui){
        ui.heading("Порты");
        subpages(ui,&mut self.screens.ports_page,&["Обзор","Порты профиля","Владельцы / детали"]);
        ui.horizontal_wrapped(|ui|{
            if equal(ui,self.port_rx.is_none(),"Обновить"){self.refresh_ports();}
            ui.checkbox(&mut self.screens.port_auto,"Автообновление");
            ui.label(format!("{} с",self.settings.port_seconds));
            if self.port_rx.is_some(){ui.spinner();ui.label("Снимок сокетов…");}
        });
        if self.screens.ports_page==1{self.port_expectations(ui);return;}
        if self.port_result.is_none(){ui.label("Получите локальный снимок. Сетевые подключения не сканируются.");return;}
        let snapshot=match self.port_result.as_ref().unwrap(){
            Ok(s)=>s,Err(e)=>{ui.colored_label(egui::Color32::YELLOW,format!("Снимок недоступен: {e}"));return;}
        };
        let stale=snapshot.received.elapsed()>Duration::from_secs(self.settings.port_seconds*3);
        ui.label(format!("Локальный снимок netstat2 · {} · {}",utc_stamp(snapshot.time),if stale{"устарел"}else{"получен"}));
        if let Some(e)=&snapshot.partial{mark(ui,false,e);}
        ui.small("UDP — локальная привязка. Пустой результат и недоступный PID не доказывают, что порт свободен.");
        let expectations=self.projects[self.selected].profiles.iter().find(|p|p.id==self.draft.profiles[self.profile].id).map(|p|p.port_expectations.as_slice()).unwrap_or(&[]);
        if self.screens.ports_page==2{
            let mut navigate=None;
            egui::ScrollArea::both().show(ui,|ui|{
                egui::Grid::new("expected_vs_actual").striped(true).show(ui,|ui|{
                    for h in ["Ожидание","Локальный сокет","Состояние / причина","Действие"]{ui.strong(h);}ui.end_row();
                    for e in expectations.iter().filter(|e|e.enabled){
                        ui.label(format!("{}:{} {} {}",e.protocol.name(),e.port,if e.address.is_empty(){"any"}else{&e.address},e.label));
                        let hits=snapshot.rows.iter().filter(|r|e.matches(r)).collect::<Vec<_>>();
                        if hits.is_empty(){
                            ui.label("Не обнаружен");mark(ui,false,if stale||snapshot.partial.is_some(){"Неопределён — обновите снимок"}else{"В снимке не обнаружен; свободность не проверялась"});ui.label("—");
                        }else{
                            ui.label(hits.iter().map(|r|r.address.to_string()).collect::<Vec<_>>().join(", "));
                            let owner=if stale{None}else{hits.iter().find_map(|r|self.socket_owner(snapshot,r))};
                            let valid=owner.filter(|a|a.record.project_id==self.draft.id&&a.record.profile_id==self.draft.profiles[self.profile].id&&
                                (e.task_id.is_empty()||a.record.task_id==e.task_id));
                            if let Some(a)=valid{
                                mark(ui,true,"Подтверждённая задача");if ui.button("К задаче").clicked(){navigate=Some(a.record.id.clone());}
                            }else{
                                mark(ui,false,"Другой или неидентифицированный процесс / возможное перекрытие адресов");ui.label("Проверить права и настройки порта");
                            }
                        }ui.end_row();
                    }
                });
            });
            if let Some(id)=navigate{self.screens.selected_run=id;self.screens.process_page=1;self.tab=Tab::Processes;}
            return;
        }
        ui.horizontal_wrapped(|ui|{
            egui::ComboBox::from_id_salt("socket_proto").selected_text(["TCP + UDP","TCP","UDP"][self.screens.port_protocol]).show_ui(ui,|ui|{
                for(i,p)in ["TCP + UDP","TCP","UDP"].iter().enumerate(){ui.selectable_value(&mut self.screens.port_protocol,i,*p);}
            });
            egui::ComboBox::from_id_salt("socket_family").selected_text(["IPv4 + IPv6","IPv4","IPv6"][self.screens.port_family]).show_ui(ui,|ui|{
                for(i,f)in ["IPv4 + IPv6","IPv4","IPv6"].iter().enumerate(){ui.selectable_value(&mut self.screens.port_family,i,*f);}
            });
            ui.add(egui::TextEdit::singleline(&mut self.screens.port_query).hint_text("Порт, PID, имя"));
            ui.checkbox(&mut self.screens.only_expected,"Только ожидаемые");
        });
        let q=self.screens.port_query.to_lowercase();let mut selected=self.screens.socket_index;
        egui::ScrollArea::both().id_salt("socket_table").max_height((ui.available_height()*0.58).max(130.)).show(ui,|ui|{
            egui::Grid::new("socket_rows").striped(true).show(ui,|ui|{
                for h in ["Адрес","Порт","Протокол","Состояние","PID","Имя процесса"]{ui.strong(h);}ui.end_row();
                for(i,r)in snapshot.rows.iter().enumerate(){
                    let proc=if self.screens.port_protocol==1&&r.protocol!=Protocol::Tcp||self.screens.port_protocol==2&&r.protocol!=Protocol::Udp{continue;}else{r.protocol.name()};
                    if self.screens.port_family==1&&!r.address.is_ipv4()||self.screens.port_family==2&&!r.address.is_ipv6(){continue;}
                    if self.screens.only_expected&&!expectations.iter().any(|e|e.matches(r)){continue;}
                    let pids=r.pids.iter().map(u32::to_string).collect::<Vec<_>>().join(", ");
                    let names=r.pids.iter().filter_map(|p|snapshot.identities.get(p).map(|x|x.0.as_str())).collect::<Vec<_>>().join(", ");
                    if !format!("{} {pids} {names}",r.address).to_lowercase().contains(&q){continue;}
                    if ui.selectable_label(selected==i,r.address.ip().to_string()).clicked(){selected=i;}
                    ui.label(r.address.port().to_string());ui.label(proc);ui.label(if r.protocol==Protocol::Tcp{"LISTEN"}else{"bind"});
                    ui.label(if pids.is_empty(){"Не определён"}else{&pids});ui.label(if names.is_empty(){"Недоступно"}else{&names});ui.end_row();
                }
            });
        });
        self.screens.socket_index=selected;
        let mut navigate=None;
        if let Some(r)=snapshot.rows.get(selected){
            ui.separator();ui.strong("Выбранный сокет");ui.monospace(format!("{} · {}",r.address,r.protocol.name()));
            if let Some(a)=(!stale).then(||self.socket_owner(snapshot,r)).flatten(){
                ui.label(format!("{} / {} · Run {}",a.record.project_name,a.record.profile_name,a.record.id));
                if equal(ui,true,"К задаче"){navigate=Some(a.record.id.clone());}
            }else{ui.small("Принадлежность RunId не подтверждена. Остановка чужого PID недоступна.");}
            if equal(ui,true,"Копировать PID"){ui.ctx().copy_text(r.pids.iter().map(u32::to_string).collect::<Vec<_>>().join(", "));}
        }
        if let Some(id)=navigate{self.screens.selected_run=id;self.screens.process_page=1;self.tab=Tab::Processes;}
    }
    fn socket_owner<'a>(&'a self,snapshot:&SocketSnapshot,r:&PortRow)->Option<&'a runs::Active>{
        self.service.owner(&r.pids,&self.system).filter(|a|snapshot.identities.get(&a.record.pid).map(|x|x.1)==a.record.creation)
    }
    fn port_expectations(&mut self,ui:&mut egui::Ui){
        let can_edit=!self.read_only();
        ui.label("Ожидания хранятся в черновике профиля. Удаление записи не освобождает сокет.");
        let p=&mut self.draft.profiles[self.profile];
        let tasks=p.tasks.iter().map(|t|(t.id.clone(),t.name.clone())).collect::<Vec<_>>();
        let mut remove=None;
        egui::ScrollArea::vertical().id_salt("port_expectation_editor").auto_shrink([false,false]).show(ui,|ui|{
            ui.add_enabled_ui(can_edit,|ui|{
                for(i,e)in p.port_expectations.iter_mut().enumerate(){
                    ui.push_id(i,|ui|ui.group(|ui|{
                        ui.horizontal_wrapped(|ui|{
                            ui.checkbox(&mut e.enabled,"Включён");
                            egui::ComboBox::from_id_salt("proto").selected_text(e.protocol.name()).show_ui(ui,|ui|{
                                ui.selectable_value(&mut e.protocol,Protocol::Tcp,"TCP");ui.selectable_value(&mut e.protocol,Protocol::Udp,"UDP");
                            });
                            ui.label("Порт");ui.add(egui::DragValue::new(&mut e.port).range(1..=65535));
                            if ui.button("Удалить").clicked(){remove=Some(i);}
                        });
                        text_field(ui,"Адрес IPv4/IPv6 (пусто — любой)",&mut e.address);
                        text_field(ui,"Метка",&mut e.label);
                        egui::ComboBox::from_id_salt("owner_task").selected_text(tasks.iter().find(|(id,_)|id==&e.task_id).map(|(_,n)|n.as_str()).unwrap_or("Без назначения")).show_ui(ui,|ui|{
                            ui.selectable_value(&mut e.task_id,String::new(),"Без назначения");
                            for(id,name)in &tasks{ui.selectable_value(&mut e.task_id,id.clone(),name);}
                        });
                        if let Err(error)=e.validate(){mark(ui,false,&error);}
                    }));
                }
                if let Some(i)=remove{p.port_expectations.remove(i);}
                if equal(ui,p.port_expectations.len()<500,"Добавить порт"){p.port_expectations.push(PortExpectation::default());}
            });
        });
    }

    pub(super) fn journal_table(&mut self,ui:&mut egui::Ui,max_height:f32){
        let q=self.journal_filter.to_lowercase();
        egui::ScrollArea::both().id_salt("journal_table").max_height(max_height).show(ui,|ui|{
            egui::Grid::new("journal_grid").striped(true).show(ui,|ui|{
                for h in ["Время UTC","Контекст","Тип","Состояние","Детали"]{ui.strong(h);}ui.end_row();
                for j in &self.journal{
                    if !format!("{} {} {} {} {}",j.project,j.profile,j.kind,j.result,j.detail).to_lowercase().contains(&q){continue;}
                    ui.label(utc_stamp(j.time));ui.label(format!("{} / {}",j.project,j.profile));
                    ui.label(&j.kind);ui.label(&j.result);ui.label(&j.detail);ui.end_row();
                }
            });
        });
    }
    pub(super) fn show_journal(&mut self,ctx:&egui::Context){
        if !self.journal_window{return;}
        let mut open=true;
        egui::Window::new("Журнал операций").open(&mut open).default_size(egui::vec2(850.,440.)).show(ctx,|ui|{
            ui.add(egui::TextEdit::singleline(&mut self.journal_filter).hint_text("Фильтр контекста, типа, результата, детали"));
            if equal(ui,true,"Предпросмотр экспорта"){
                self.settings_ui.export_log=Some(self.journal.iter().map(|j|format!("{} · {} · {} · {} · {}",utc_stamp(j.time),j.project,j.kind,j.result,j.detail)).collect::<Vec<_>>().join("\n"));
            }
            self.journal_table(ui,340.);
        });
        self.journal_window=open;
    }
}
