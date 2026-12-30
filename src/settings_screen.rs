//! Настройки, явный перенос данных и восстановление. Не изменяет реестр/SDK/файлы проектов.
use super::*;
use crate::{environments::store, state::{Backup, Settings, Theme}};
use std::path::Path;

pub(super) enum DataOutcome {
    Message(String),
    Project(Project),
    Backup(Backup),
    Recovery { backup: Backup, before: BTreeMap<String,String>, file: PathBuf },
}
pub(super) struct SettingsUi {
    edit: Settings,
    section: usize,
    pub job: Option<Work<DataOutcome>>,
    pub project_path: String,
    pub import_project: Option<Project>,
    backup_path: String,
    recovery_path: String,
    include_journal: bool,
    local_paths: bool,
    export_ack: bool,
    restore: Option<Backup>,
    restore_ack: bool,
    clear: bool,
    clear_ack: bool,
    pub export_log: Option<String>,
    log_path: String,
    log_ack: bool,
}
impl SettingsUi {
    pub fn new(edit:Settings)->Self{
        Self{edit,section:0,job:None,project_path:String::new(),import_project:None,
            backup_path:String::new(),recovery_path:String::new(),include_journal:false,local_paths:false,
            export_ack:false,restore:None,restore_ack:false,clear:false,clear_ack:false,
            export_log:None,log_path:String::new(),log_ack:false}
    }
}
fn edit(ui:&mut egui::Ui,label:&str,value:&mut String){ui.label(label);ui.add(egui::TextEdit::singleline(value).desired_width(f32::INFINITY));}
fn button(ui:&mut egui::Ui,enabled:bool,label:&str)->bool{
    ui.add_enabled(enabled,egui::Button::new(label).min_size(egui::vec2(144.,32.)).truncate()).on_hover_text(label).clicked()
}

impl App {
    pub(super) fn apply_visuals(&mut self,ctx:&egui::Context){
        ctx.set_visuals(match self.settings.theme{Theme::Dark=>egui::Visuals::dark(),Theme::Light=>egui::Visuals::light(),Theme::System=>self.system_visuals.clone()});
        ctx.set_zoom_factor(self.settings.scale);
        crate::workspace::set_read_timeout(self.settings.read_timeout_seconds);
    }
    fn save_app_settings(&mut self,ctx:&egui::Context,frame:&mut eframe::Frame){
        let mut next=self.settings_ui.edit.clone();next.last_project=self.settings.last_project.clone();next.last_profiles=self.settings.last_profiles.clone();next.normalize();
        if self.read_only(){self.status="Хранилище только для чтения.".into();return;}
        match state::save(frame,state::APP_KEY,&next){
            Ok(())=>{
                self.settings=next.clone();self.settings_ui.edit=next;self.apply_visuals(ctx);self.settings_dirty=false;
                self.journal.truncate(self.settings.journal_entries);self.service.history.truncate(self.settings.history_entries);
                self.journal_dirty=true;self.service.changed=true;
                self.status="Настройки приложения сохранены; проектный черновик не изменился.".into();
                self.record("Настройки","Сохранено","Политики интерфейса и ограничений.");
            }
            Err(e)=>self.status=e,
        }
    }
    pub(super) fn settings_page(&mut self,ui:&mut egui::Ui,frame:&mut eframe::Frame){
        ui.heading("Настройки");
        ui.horizontal_wrapped(|ui|{
            for(i,name)in ["Интерфейс","Общие","Хранилище","Безопасность","О программе"].iter().enumerate(){ui.selectable_value(&mut self.settings_ui.section,i,*name);}
        });ui.separator();
        if self.settings_ui.job.is_some(){ui.horizontal(|ui|{ui.spinner();ui.label("Операция с локальными данными…");});}
        egui::ScrollArea::vertical().id_salt("settings_scroll").auto_shrink([false,false]).show(ui,|ui|{
            match self.settings_ui.section{
                0=>self.ui_settings(ui,frame),
                1=>self.policy_settings(ui,frame),
                2=>self.storage_settings(ui,frame),
                3=>self.security_settings(ui,frame),
                _=>self.about_settings(ui),
            }
        });
    }
    fn ui_settings(&mut self,ui:&mut egui::Ui,frame:&mut eframe::Frame){
        ui.strong("Внешний вид");
        let s=&mut self.settings_ui.edit;
        ui.horizontal_wrapped(|ui|{
            ui.label("Тема");
            egui::ComboBox::from_id_salt("theme").selected_text(match s.theme{Theme::Dark=>"Тёмная",Theme::Light=>"Светлая",Theme::System=>"Системная"}).show_ui(ui,|ui|{
                ui.selectable_value(&mut s.theme,Theme::Dark,"Тёмная");ui.selectable_value(&mut s.theme,Theme::Light,"Светлая");ui.selectable_value(&mut s.theme,Theme::System,"Системная / исходная");
            });
            ui.add(egui::Slider::new(&mut s.scale,0.9..=1.5).text("Масштаб").fixed_decimals(2));
        });
        ui.checkbox(&mut s.compact,"Компактная боковая навигация");
        ui.small("При узком окне навигация автоматически сворачивается до значков.");
        ui.group(|ui|{
            ui.strong("Предварительный вид статусов");
            ui.colored_label(egui::Color32::from_rgb(125,194,145),"Соответствует");
            ui.colored_label(egui::Color32::from_rgb(234,183,95),"Предупреждение");
            ui.label("Не проверено");
        });
        let mut save=false;
        ui.horizontal_wrapped(|ui|{
            if button(ui,!self.read_only(),"Сохранить"){save=true;}
            if button(ui,true,"Сбросить вид"){
                let d=Settings::default();self.settings_ui.edit.theme=d.theme;self.settings_ui.edit.scale=d.scale;self.settings_ui.edit.compact=d.compact;
            }
        });
        if save{self.save_app_settings(ui.ctx(),frame);}
    }
    fn policy_settings(&mut self,ui:&mut egui::Ui,frame:&mut eframe::Frame){
        ui.strong("Фоновые операции и журнал");
        let s=&mut self.settings_ui.edit;
        ui.horizontal_wrapped(|ui|{ui.label("Тайм-аут проверки версии (с)");ui.add(egui::DragValue::new(&mut s.read_timeout_seconds).range(2..=120));});
        ui.horizontal_wrapped(|ui|{ui.label("Период метрик (с)");ui.add(egui::DragValue::new(&mut s.metric_seconds).range(1..=60));});
        ui.horizontal_wrapped(|ui|{ui.label("Период автообновления портов (с)");ui.add(egui::DragValue::new(&mut s.port_seconds).range(2..=300));});
        ui.horizontal_wrapped(|ui|{ui.label("Буфер нового запуска, KiB на поток");ui.add(egui::DragValue::new(&mut s.log_kib).range(16..=1024));});
        ui.horizontal_wrapped(|ui|{ui.label("Максимум записей журнала");ui.add(egui::DragValue::new(&mut s.journal_entries).range(20..=2000));});
        ui.horizontal_wrapped(|ui|{ui.label("Максимум записей истории запуска");ui.add(egui::DragValue::new(&mut s.history_entries).range(10..=500));});
        ui.small("Лимиты применяются только после сохранения. Тайм-ауты системных установщиков определяются их адаптерами; внешняя установка не отменяется автоматически.");
        let mut save=false;
        ui.horizontal_wrapped(|ui|{
            if button(ui,!self.read_only(),"Сохранить"){save=true;}
            if button(ui,true,"Сбросить параметры"){
                let d=Settings::default();let s=&mut self.settings_ui.edit;
                s.read_timeout_seconds=d.read_timeout_seconds;s.metric_seconds=d.metric_seconds;s.port_seconds=d.port_seconds;s.log_kib=d.log_kib;
                s.journal_entries=d.journal_entries;s.history_entries=d.history_entries;
            }
            if button(ui,!self.read_only(),"Очистить журнал"){self.settings_ui.clear=true;self.settings_ui.clear_ack=false;}
        });
        if save{self.save_app_settings(ui.ctx(),frame);}
    }
    fn storage_settings(&mut self,ui:&mut egui::Ui,frame:&mut eframe::Frame){
        ui.strong("Состояние локального хранилища");
        if self.read_only(){ui.colored_label(egui::Color32::YELLOW,&self.storage_problem);}
        else{ui.label("Ключи eframe доступны и читаются.");}
        ui.label(format!("Сохранённых проектов: {} · записей журнала: {} · история запусков: {}",self.saved_projects().len(),self.journal.len(),self.service.history.len()));
        if let Some(s)=frame.storage_mut(){
            egui::Grid::new("storage_keys").striped(true).show(ui,|ui|{
                for key in [SETTINGS_KEY,store::KEY,state::BUNDLES_KEY,state::APP_KEY,state::JOURNAL_KEY,state::RUNS_KEY] {
                    ui.monospace(key);let value=s.get_string(key);
                    ui.label(value.as_ref().map(|v|format!("{} байт",v.len())).unwrap_or_else(||"Не создан".into()));ui.end_row();
                }
            });
        }
        ui.small("Место хранения выбирается eframe. На Windows — локальный каталог данных приложения, не папка проекта. flush не предоставляет отчёта об ошибке физической записи.");
        ui.separator();ui.strong("Резервная копия приложения");
        edit(ui,"Абсолютный путь файла RON",&mut self.settings_ui.backup_path);
        ui.checkbox(&mut self.settings_ui.include_journal,"Включить ограниченный обезличенный журнал");
        ui.checkbox(&mut self.settings_ui.local_paths,"Копия для этой машины: сохранить корни и часть локальных путей");
        ui.small("Исключаются password verifier, доверие к CLI, pins, значения переменных, произвольные ресурсы, исходники, venv/пакеты и реестр. Произвольные описания и argv могут содержать конфиденциальные сведения; проверьте копию перед передачей.");
        ui.checkbox(&mut self.settings_ui.export_ack,"Проверил состав и место сохранения");
        let idle=self.settings_ui.job.is_none()&&!self.tools.busy()&&!self.environments.busy()&&self.service.active.is_empty();
        ui.horizontal_wrapped(|ui|{
            if button(ui,idle&&self.settings_ui.export_ack&&!self.read_only(),"Резервная копия"){self.start_backup(frame);}
            if button(ui,idle&&!self.dirty(),"Предпросмотр восстановления"){self.start_restore();}
        });
        if self.read_only(){
            ui.separator();ui.strong("Восстановление исходных ключей");
            ui.small("Нечитаемые ключи не будут перезаписаны автоматически. Recovery-файл содержит исходные локальные данные (в том числе возможные устаревшие секреты); не передавайте его другим лицам.");
            edit(ui,"Абсолютный путь нового локального recovery-файла",&mut self.settings_ui.recovery_path);
            if button(ui,idle&&self.settings_ui.export_ack,"Сохранить исходные ключи"){
                if let Some(s)=frame.storage_mut(){
                    let raw=state::raw_recovery(&*s);let path=PathBuf::from(&self.settings_ui.recovery_path);
                    self.settings_ui.job=Some(background(move||{state::write_manifest(&path,&raw)?;Ok(DataOutcome::Message("Исходные ключи сохранены в локальном recovery-файле.".into()))}));
                }else{self.status="Хранилище недоступно.".into();}
            }
        }
        if let Some(b)=&self.settings_ui.restore{
            ui.separator();ui.strong("План восстановления");
            ui.label(format!("Проекты: {} → {}; шаблоны: {}; комплекты: {}; журнал: {}",self.saved_projects().len(),b.projects.len(),b.templates.len(),b.bundles.len(),b.journal.len()));
            for p in &b.projects{ui.label(format!("{} · {} профилей",p.name,p.profiles.len()));}
            ui.small(if b.local_paths{"Копия содержит машинные пути. Проверьте соответствие этой машине."}else{"Переносимая копия: корни проекта потребуется указать заново."});
            ui.small("До записи создаётся отдельный локальный recovery-файл исходных ключей. Он может содержать значения старых настроек. Установка пакетов, реестр, файлы и резервные копии проектов не изменяются.");
            ui.checkbox(&mut self.settings_ui.restore_ack,"Проверил замену данных и разрешаю создание локального recovery-файла");
            ui.horizontal_wrapped(|ui|{
                if button(ui,idle&&self.settings_ui.restore_ack&&!self.dirty(),"Восстановить"){self.confirm_restore(frame);}
                if button(ui,true,"Отмена"){self.settings_ui.restore=None;self.settings_ui.restore_ack=false;}
            });
        }
    }
    fn security_settings(&mut self,ui:&mut egui::Ui,frame:&mut eframe::Frame){
        ui.strong("Локальные регистрации выбранного профиля");
        ui.small("Найденный или зарегистрированный файл не означает автоматическое доверие. Отзыв регистрации не удаляет файлы.");
        let mut revoke=None;
        let p=&self.draft.profiles[self.profile];
        egui::ScrollArea::horizontal().show(ui,|ui|{
            egui::Grid::new("local_trust").striped(true).show(ui,|ui|{
                for h in ["Область","Команда","Путь","Действие"]{ui.strong(h);}ui.end_row();
                for (name,file) in &p.pins{
                    ui.label("Pin");ui.label(name);ui.monospace(file.display().to_string());
                    if button(ui,!self.read_only(),"Снять pin"){revoke=Some((0,name.clone(),file.clone()));}ui.end_row();
                }
                for (name,files) in &p.tool_locations{for file in files{
                    ui.label("Регистрация");ui.label(name);ui.monospace(file.display().to_string());
                    if button(ui,!self.read_only(),"Забыть файл"){revoke=Some((1,name.clone(),file.clone()));}ui.end_row();
                }}
                for(name,file)in &p.manager_paths{
                    ui.label("Поставщик");ui.label(name);ui.monospace(file.display().to_string());
                    if button(ui,!self.read_only(),"Отозвать путь"){revoke=Some((2,name.clone(),file.clone()));}ui.end_row();
                }
            });
        });
        if let Some((kind,name,file))=revoke{
            let p=&mut self.draft.profiles[self.profile];
            match kind{0=>{p.pins.remove(&name);},1=>crate::tools::detection::forget(p,&name,&file),_=>{p.manager_paths.remove(&name);}}
            self.status="Регистрация отозвана в черновике. Примените профиль.".into();self.tools.invalidate();
        }
        ui.separator();ui.strong("Защита глобального PATH Windows");
        #[cfg(windows)] { ui.add_enabled_ui(!self.read_only(),|ui|self.windows_path.security_ui(ui,frame)); }
        #[cfg(not(windows))] { let _=frame;ui.label("Редактор Windows PATH недоступен на этой платформе."); }
    }
    fn about_settings(&mut self,ui:&mut egui::Ui){
        ui.heading("Dev Workspace");
        ui.label(format!("Версия {} · {} / {}",env!("CARGO_PKG_VERSION"),std::env::consts::OS,std::env::consts::ARCH));
        ui.label("Rust / eframe 0.31 · sysinfo 0.33 · netstat2 0.11");
        ui.label(if cfg!(windows){"Windows: WinReg, Argon2 verifier, Job Objects (если разрешены ОС)"}else{"Windows-специфичные функции недоступны на текущей платформе"});
        ui.small("Локальное приложение. Автоматическая отправка диагностики и телеметрии Dev Workspace не предусмотрена.");
        if button(ui,true,"Копировать диагностику"){
            ui.ctx().copy_text(format!("Dev Workspace {}\nOS: {} / {}\nStorage: {}\nProjects: {}\nActive runs: {}\neframe 0.31",
                env!("CARGO_PKG_VERSION"),std::env::consts::OS,std::env::consts::ARCH,if self.read_only(){"read-only"}else{"available"},self.saved_projects().len(),self.service.active.len()));
        }
    }
    pub(super) fn start_project_export(&mut self){
        if self.settings_ui.job.is_some()||!self.applied(){return;}
        let path=PathBuf::from(&self.settings_ui.project_path);let passport=state::project_passport(&self.draft);
        self.settings_ui.job=Some(background(move||{state::write_manifest(&path,&passport)?;Ok(DataOutcome::Message("Переносимый паспорт экспортирован.".into()))}));
    }
    pub(super) fn start_project_import(&mut self){
        if self.settings_ui.job.is_some(){return;}
        let path=PathBuf::from(&self.settings_ui.project_path);
        self.settings_ui.job=Some(background(move||{let p=state::read_manifest::<state::Passport>(&path)?;Ok(DataOutcome::Project(state::import_project(p)?))}));
    }
    fn start_backup(&mut self,frame:&mut eframe::Frame){
        if self.settings_ui.job.is_some(){return;}
        self.tools.save(frame);self.environments.save(frame);
        let projects=self.saved_projects();
        let data=if let Some(s)=frame.storage_mut(){state::backup(Some(&*s),&projects,&self.settings,&self.journal,self.settings_ui.include_journal,self.settings_ui.local_paths)}else{Err("Хранилище недоступно.".into())};
        match data{
            Ok(data)=>{let path=PathBuf::from(&self.settings_ui.backup_path);
                self.settings_ui.job=Some(background(move||{state::write_manifest(&path,&data)?;Ok(DataOutcome::Message("Резервная копия приложения создана.".into()))}));},
            Err(e)=>self.status=e,
        }
    }
    fn start_restore(&mut self){
        if self.settings_ui.job.is_some(){return;}
        let path=PathBuf::from(&self.settings_ui.backup_path);
        self.settings_ui.restore=None;self.settings_ui.restore_ack=false;
        self.settings_ui.job=Some(background(move||{
            let mut b=state::read_manifest::<Backup>(&path)?;state::check_backup(&mut b)?;Ok(DataOutcome::Backup(b))
        }));
    }
    fn confirm_restore(&mut self,frame:&mut eframe::Frame){
        if self.dirty()||self.settings_ui.job.is_some()||self.tools.busy()||self.environments.busy()||!self.service.active.is_empty(){return;}
        let Some(backup)=self.settings_ui.restore.take()else{return;};
        let Some(storage)=frame.storage_mut()else{self.status="Хранилище недоступно.".into();return;};
        let before=state::raw_recovery(&*storage);
        let source=PathBuf::from(&self.settings_ui.backup_path);
        let path=match state::recovery_path(&source){Ok(p)=>p,Err(e)=>{self.status=e;return;}};
        self.settings_ui.restore_ack=false;
        self.settings_ui.job=Some(background(move||{
            state::write_manifest(&path,&before)?;
            Ok(DataOutcome::Recovery{backup,before,file:path})
        }));
    }
    pub(super) fn poll_data(&mut self,ctx:&egui::Context,frame:&mut eframe::Frame){
        let Some(outcome)=completed(&mut self.settings_ui.job)else{return;};
        match outcome{
            Err(e)=>{self.status=format!("Ошибка операции с данными: {e}");self.record("Данные","Ошибка","Операция завершилась ошибкой.");}
            Ok(DataOutcome::Message(s))=>{self.status=s;self.record("Данные","Завершено","Операция с локальным файлом завершена.");}
            Ok(DataOutcome::Project(p))=>{self.settings_ui.import_project=Some(p);self.status="Паспорт прочитан, проверьте предпросмотр.".into();}
            Ok(DataOutcome::Backup(b))=>{self.settings_ui.restore=Some(b);self.settings_ui.restore_ack=false;self.status="Резервная копия проверена. Запись ещё не выполнялась.".into();}
            Ok(DataOutcome::Recovery{backup,before,file})=>{
                let unchanged=frame.storage_mut().is_some_and(|s|state::raw_recovery(&*s)==before);
                if !unchanged||self.dirty()||self.tools.busy()||self.environments.busy()||!self.service.active.is_empty(){
                    self.status=format!("Исходное состояние изменилось, восстановление отменено. Recovery: {}",file.display());return;
                }
                // Не уничтожать историю файловых backup при обычном переносимом восстановлении.
                let old_history=frame.storage_mut().and_then(|s|state::load::<store::Library>(Some(&*s),store::KEY).ok()).map(|l|l.history).unwrap_or_default();
                match state::prepare_restore(&backup,old_history).and_then(|v|state::restore_keys(frame,&v)){
                    Err(e)=>{self.status=format!("{e} Recovery: {}",file.display());}
                    Ok(())=>{
                        self.projects=backup.projects;self.staged=None;self.session_vars.clear();self.clear_session_input();
                        if self.projects.is_empty(){self.projects.push(Project::new());self.staged=Some(0);}
                        self.settings=backup.settings;self.settings.normalize();self.journal=backup.journal;
                        self.storage_problem.clear();
                        // Если отдельный ключ истории запусков был повреждён, сохраняем режим диагностики.
                        if let Some(s)=frame.storage_mut(){
                            if let Err(e)=state::load::<Vec<runs::Record>>(Some(&*s),state::RUNS_KEY){self.storage_problem=e;}
                            self.tools=crate::tools::ui::Page::new(Some(&*s));
                            self.environments=crate::environments::ui::Page::new(Some(&*s));
                        }
                        self.settings_ui.edit=self.settings.clone();self.choose_project(0);self.apply_visuals(ctx);
                        self.record("Данные","Восстановлено","Заменены локальные настройки; исходные ключи сохранены в recovery.");
                        self.status=format!("Данные восстановлены. Recovery: {}",file.display());
                    }
                }
            }
        }
    }
    pub(super) fn show_data_dialogs(&mut self,ctx:&egui::Context,frame:&mut eframe::Frame){
        if self.settings_ui.clear{
            let mut confirm=false;let mut cancel=false;
            egui::Window::new("Очистить журнал операций").collapsible(false).show(ctx,|ui|{
                ui.label("Файлы резервных копий и история запусков не удаляются.");
                ui.checkbox(&mut self.settings_ui.clear_ack,"Подтверждаю очистку записей журнала");
                ui.horizontal(|ui|{if button(ui,self.settings_ui.clear_ack&&!self.read_only(),"Очистить"){confirm=true;}if button(ui,true,"Отмена"){cancel=true;}});
            });
            if confirm{let empty:Vec<JournalEntry>=vec![];match state::save(frame,state::JOURNAL_KEY,&empty){
                Ok(())=>{self.journal.clear();self.journal_dirty=false;self.status="Журнал очищен.".into();},Err(e)=>self.status=e,
            }self.settings_ui.clear=false;}
            else if cancel{self.settings_ui.clear=false;}
        }
        if let Some(text)=self.settings_ui.export_log.clone(){
            let mut write=false;let mut close=false;
            egui::Window::new("Предпросмотр экспорта").default_width(620.).collapsible(false).show(ctx,|ui|{
                ui.small("Известные значения переменных маскированы. Проверьте наличие других секретов в тексте.");
                egui::ScrollArea::vertical().max_height(240.).show(ui,|ui|{ui.monospace(&text);});
                edit(ui,"Абсолютный путь нового файла RON",&mut self.settings_ui.log_path);
                ui.checkbox(&mut self.settings_ui.log_ack,"Проверил вывод и разрешаю экспорт");
                ui.horizontal_wrapped(|ui|{
                    if button(ui,self.settings_ui.log_ack&&self.settings_ui.job.is_none(),"Экспорт"){write=true;}
                    if button(ui,true,"Отмена"){close=true;}
                });
            });
            if write{
                let path=PathBuf::from(&self.settings_ui.log_path);
                self.settings_ui.job=Some(background(move||{state::write_manifest(&path,&text)?;Ok(DataOutcome::Message("Выбранный вывод экспортирован.".into()))}));
                self.settings_ui.export_log=None;self.settings_ui.log_ack=false;
            }else if close{self.settings_ui.export_log=None;self.settings_ui.log_ack=false;}
        }
        let _=Path::new("");
    }
}
