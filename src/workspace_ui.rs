use crate::{
    path::{layout::{action_button, editor_columns, editor_with_preview},
        scanner::{Preview, profile_directory}, path_key, path_rows, PathEntry, Resolver},
    runs::{self, LaunchPlan},
    state::{self, Settings, JournalEntry},
    workspace::{label, open_folder, open_terminal, process_tree, PortRow, Protocol,
        Profile, Project, Task, MIB, SETTINGS_KEY},
};
use eframe::egui;
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};
use sysinfo::{Pid, ProcessesToUpdate, System};
#[path = "workspace_screens.rs"]
mod screens;
#[path = "settings_screen.rs"]
mod settings_screen;
use screens::{Screens, SocketSnapshot, ProjectAction};
use settings_screen::SettingsUi;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Project,
    Path,
    Tools,
    Environments,
    Processes,
    Ports,
    Settings,
}

impl Tab {
    const ALL: [Self; 7] = [
        Self::Project,
        Self::Path,
        Self::Tools,
        Self::Environments,
        Self::Processes,
        Self::Ports,
        Self::Settings,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Project => "Проект",
            Self::Path => "PATH",
            Self::Tools => "Инструменты",
            Self::Environments => "Окружения",
            Self::Processes => "Процессы",
            Self::Ports => "Порты",
            Self::Settings => "Настройки",
        }
    }

    fn icon(self) -> &'static [&'static [(f32, f32)]] {
        match self {
            Self::Project => &[&[
                (1., 13.),
                (1., 4.),
                (6., 4.),
                (8., 6.),
                (15., 6.),
                (15., 13.),
                (1., 13.),
            ]],
            Self::Path => &[
                &[(1., 4.), (8., 4.), (8., 12.), (15., 12.)],
                &[(12., 9.), (15., 12.), (12., 15.)],
            ],
            Self::Tools => &[
                &[(2., 5.), (14., 5.), (14., 14.), (2., 14.), (2., 5.)],
                &[(5., 5.), (5., 2.), (11., 2.), (11., 5.)],
            ],
            Self::Environments => &[
                &[(8., 1.), (15., 5.), (8., 9.), (1., 5.), (8., 1.)],
                &[(1., 9.), (8., 13.), (15., 9.)],
            ],
            Self::Processes => {
                &[&[(1., 9.), (4., 9.), (6., 3.), (9., 13.), (11., 7.), (15., 7.)]]
            }
            Self::Settings => &[&[(8.,1.),(15.,5.),(15.,12.),(8.,16.),(1.,12.),(1.,5.),(8.,1.)], &[(5.,8.),(8.,5.),(11.,8.),(8.,11.),(5.,8.)]],
            Self::Ports => &[
                &[(4., 3.), (4., 9.), (12., 9.), (12., 3.)],
                &[(3., 6.), (13., 6.)],
                &[(8., 9.), (8., 15.)],
            ],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PathPage {
    #[cfg(windows)]
    Windows,
    Profile,
    Effective,
}

impl Default for PathPage {
    fn default() -> Self {
        #[cfg(windows)]
        {
            Self::Windows
        }
        #[cfg(not(windows))]
        {
            Self::Profile
        }
    }
}

fn nav_button(ui: &mut egui::Ui, tab: Tab, active: bool, compact: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 34.0),
        egui::Sense::click(),
    );
    let visuals = ui.visuals();

    if active || response.hovered() {
        let fill = if active {
            visuals.selection.bg_fill
        } else {
            visuals.widgets.hovered.bg_fill
        };
        ui.painter().rect_filled(rect, 5.0, fill);
    }

    let color = if active {
        visuals.selection.stroke.color
    } else {
        visuals.text_color()
    };
    let origin = rect.left_center() + egui::vec2(10.0, -8.0);

    for line in tab.icon() {
        let points: Vec<_> = line
            .iter()
            .map(|&(x, y)| origin + egui::vec2(x, y))
            .collect();
        ui.painter().line(points, egui::Stroke::new(1.5_f32, color));
    }

    if !compact { ui.painter().text(
        rect.left_center() + egui::vec2(36.0, 0.0),
        egui::Align2::LEFT_CENTER,
        tab.title(),
        egui::FontId::proportional(14.0),
        color,
    ); }

    response.on_hover_text(tab.title()).clicked()
}

type Work<T> = Receiver<Result<T, String>>;

fn background<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Work<T> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = sender.send(f());
    });
    receiver
}

fn completed<T>(receiver: &mut Option<Work<T>>) -> Option<Result<T, String>> {
    let result = match receiver.as_ref()?.try_recv() {
        Ok(result) => result,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => Err("Фоновая операция прервалась.".into()),
    };
    *receiver = None;
    Some(result)
}

fn field(ui: &mut egui::Ui, caption: &str, value: &mut String) {
    ui.horizontal(|ui| {
        ui.label(caption);
        ui.add(egui::TextEdit::singleline(value).desired_width(360.0));
    });
}

fn report(result: Result<(), String>, success: &str) -> String {
    match result {
        Ok(()) => success.to_owned(),
        Err(error) => error,
    }
}

fn resolved_text(result: Result<PathBuf, String>) -> String {
    match result {
        Ok(path) => path.display().to_string(),
        Err(error) => error,
    }
}

pub(crate) struct App {
    projects: Vec<Project>,
    draft: Project,
    selected: usize,
    profile: usize,
    task: usize,
    tab: Tab,
    path_page: PathPage,
    effective_saved: bool,
    staged: Option<usize>,
    pending_switch: Option<String>,
    storage_problem: String,
    settings: Settings,
    settings_dirty: bool,
    system_visuals: egui::Visuals,
    screens: Screens,
    settings_ui: SettingsUi,
    journal: Vec<JournalEntry>,
    journal_dirty: bool,
    journal_open: bool,
    journal_window: bool,
    journal_filter: String,
    last_page_status: String,
    busy_context: Option<(String, String, String)>,
    exit_requested: bool,
    allow_exit: bool,

    query: String,
    path_preview: Preview,
    tools: crate::tools::ui::Page,
    environments: crate::environments::ui::Page,
    port_rx: Option<Work<SocketSnapshot>>,
    port_result: Option<Result<SocketSnapshot, String>>,
    port_refresh: Instant,
    service: runs::Service,
    plan: Option<LaunchPlan>,
    plan_ack: bool,
    session_vars: BTreeMap<(String,String), Vec<(String,String)>>,
    session_name: String,
    session_value: String,
    system: System,
    last_sample: Instant,
    status: String,
    #[cfg(windows)]
    windows_path: crate::path::windows::Editor,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut errors = Vec::new();
        let mut projects:Vec<Project> = load_state(cc.storage, SETTINGS_KEY, &mut errors);
        let mut settings:Settings = load_state(cc.storage,state::APP_KEY,&mut errors);
        settings.normalize();
        let journal = load_state(cc.storage,state::JOURNAL_KEY,&mut errors);
        let history: Vec<runs::Record> = load_state(cc.storage,state::RUNS_KEY,&mut errors);
        let _: crate::environments::store::Library = load_state(cc.storage,crate::environments::store::KEY,&mut errors);
        let _: Vec<crate::tools::passport::Bundle> = load_state(cc.storage,state::BUNDLES_KEY,&mut errors);
        if cc.storage.is_none() { errors.push("Хранилище eframe недоступно.".into()); }
        state::migrate(&mut projects);
        let staged = if projects.is_empty() {
            projects.push(Project::new());
            Some(0)
        } else {None};
        let selected = projects.iter().position(|p|p.id==settings.last_project).unwrap_or(0);
        let draft=projects[selected].clone();
        let preferred=settings.last_profiles.get(&draft.id).unwrap_or(&draft.last_profile);
        let profile=draft.profiles.iter().position(|p|&p.id==preferred).unwrap_or(0);
        let mut system=System::new();
        system.refresh_cpu_usage();system.refresh_memory();
        let system_visuals=cc.egui_ctx.style().visuals.clone();
        let mut app=Self{
            projects,draft,selected,profile,task:0,tab:Tab::Project,path_page:PathPage::default(),effective_saved:false,staged,
            pending_switch:None,storage_problem:errors.join("\n"),settings:settings.clone(),settings_dirty:false,system_visuals,
            screens:Screens::default(),settings_ui:SettingsUi::new(settings),journal,journal_dirty:false,journal_open:false,journal_window:false,
            journal_filter:String::new(),last_page_status:String::new(),busy_context:None,exit_requested:false,allow_exit:false,
            query:"python".into(),path_preview:Preview::default(),tools:crate::tools::ui::Page::new(cc.storage),
            environments:crate::environments::ui::Page::new(cc.storage),port_rx:None,port_result:None,port_refresh:Instant::now(),
            service:runs::Service{history,..Default::default()},plan:None,plan_ack:false,session_vars:BTreeMap::new(),session_name:String::new(),session_value:String::new(),system,last_sample:Instant::now(),status:String::new(),
            #[cfg(windows)] windows_path:crate::path::windows::Editor::new(cc.storage),
        };
        app.apply_visuals(&cc.egui_ctx);
        app
    }
    fn read_only(&self)->bool{!self.storage_problem.is_empty()}
    fn dirty(&self)->bool{self.draft!=self.projects[self.selected] || self.staged==Some(self.selected)&&!self.draft.name.trim().is_empty()}
    fn applied(&self)->bool{!self.dirty()&&self.staged!=Some(self.selected)&&!self.read_only()}
    fn saved_projects(&self)->Vec<Project>{
        self.projects.iter().enumerate().filter(|(i,_)|Some(*i)!=self.staged).map(|(_,p)|p.clone()).collect()
    }
    fn record(&mut self, kind:&str,result:&str,detail:&str){
        state::record(&mut self.journal,&self.settings,&self.projects,&self.draft,self.profile,kind,result,detail);
        self.journal_dirty=true;
    }
    fn choose_project(&mut self,index:usize){
        if index>=self.projects.len(){return;}
        self.selected=index;self.draft=self.projects[index].clone();
        let preferred=self.settings.last_profiles.get(&self.draft.id).unwrap_or(&self.draft.last_profile);
        self.profile=self.draft.profiles.iter().position(|p|&p.id==preferred).unwrap_or(0);
        self.task=0;self.plan=None;self.plan_ack=false;
        self.settings.last_project=self.draft.id.clone();self.settings_dirty=true;
        self.screens.reset_context();
        self.tools.invalidate();self.environments.invalidate_context();self.clear_session_input();
    }
    fn request_project(&mut self,index:usize){
        if index==self.selected||index>=self.projects.len(){return;}
        if self.dirty()||self.staged==Some(self.selected){self.pending_switch=Some(self.projects[index].id.clone());}
        else {self.choose_project(index);}
    }
    fn use_profile(&mut self,index:usize){
        if index>=self.draft.profiles.len(){return;}
        self.profile=index;self.task=0;self.plan=None;self.plan_ack=false;
        self.screens.reset_context();
        self.tools.invalidate();self.environments.invalidate_context();self.clear_session_input();
        // Навигация не изменяет ревизию и не сохраняет черновик.
        self.settings.last_profiles.insert(self.draft.id.clone(),self.draft.profiles[index].id.clone());
        self.settings_dirty=true;
    }
    fn apply_draft(&mut self,frame:&mut eframe::Frame)->bool{
        if self.read_only(){self.status="Хранилище в режиме только чтения.".into();return false;}
        if let Err(e)=state::validate_project(&self.draft){self.status=e;return false;}
        if !self.draft.directory.is_empty(){
            if let Ok(root)=PathBuf::from(&self.draft.directory).canonicalize(){
                if self.projects.iter().enumerate().any(|(i,p)|i!=self.selected&&PathBuf::from(&p.directory).canonicalize().ok().as_ref()==Some(&root)){
                    self.status="Этот канонический корень уже зарегистрирован.".into();return false;
                }
            }
        }
        let mut candidate=self.draft.clone();
        candidate.last_profile=candidate.profiles.get(self.profile).map(|p|p.id.clone()).unwrap_or_default();
        state::revision(&self.projects[self.selected],&mut candidate);
        let mut next=self.projects.clone();next[self.selected]=candidate;
        state::migrate(&mut next);
        match state::save(frame,SETTINGS_KEY,&next){
            Ok(())=>{
                self.projects=next;self.staged=None;self.draft=self.projects[self.selected].clone();
                self.settings.last_profiles.insert(self.draft.id.clone(),self.draft.profiles[self.profile].id.clone());self.settings_dirty=true;
                self.plan=None;self.plan_ack=false;self.tools.invalidate();self.environments.invalidate_context();
                self.status="Настройки переданы хранилищу и прочитаны обратно. Внешние действия не выполнялись.".into();
                self.record("Проект","Сохранено","Черновик проекта применён.");
                true
            }
            Err(e)=>{self.status=e;self.record("Проект","Ошибка","Хранилище не приняло настройки.");false}
        }
    }
    fn discard_draft(&mut self){
        if self.staged==Some(self.selected){
            if self.projects.len()>1{
                self.projects.remove(self.selected);self.staged=None;
                self.choose_project(self.selected.min(self.projects.len()-1));
            }else{
                self.projects[0]=Project::new();self.choose_project(0);
            }
        }else{self.choose_project(self.selected);}
        self.status="Черновик отменён; внешние действия не отменяются.".into();
        self.record("Проект","Отменено","Черновик проекта сброшен.");
    }
    fn stage_project(&mut self,project:Project){
        if self.staged.is_some(){let i=self.staged.unwrap_or(0);self.projects[i]=project;self.choose_project(i);}
        else{self.projects.push(project);let i=self.projects.len()-1;self.staged=Some(i);self.choose_project(i);}
        self.tab=Tab::Project;self.screens.project_page=0;
        self.status="Новая запись — черновик. Укажите паспорт и примените профиль.".into();
    }
    fn poll(&mut self,ctx:&egui::Context,frame:&mut eframe::Frame){
        let finished=self.service.poll(&self.projects,&self.settings);
        for r in finished {self.journal.insert(0,JournalEntry{id:crate::environments::model::unique_id(),
            time:crate::environments::model::now(),project:r.project_id,profile:r.profile_id,kind:"Задача".into(),
            result:r.result,detail:format!("Run {} · код {:?}",r.id,r.code)});self.journal_dirty=true;}
        self.journal.truncate(self.settings.journal_entries);
        self.path_preview.poll();
        self.tools.poll(ctx);self.environments.poll(ctx);
        let activity=self.tools.package_activity().map(|s|format!("Инструменты: {s}"))
            .or_else(||self.environments.activity().map(|s|format!("Окружение: {s}")));
        if let Some(activity)=activity{
            if self.busy_context.is_none(){
                let p=self.draft.profiles.get(self.profile).map(|x|x.id.clone()).unwrap_or_default();
                self.busy_context=Some((self.draft.id.clone(),p,activity.clone()));
                self.record("Фоновая операция","Выполняется",&activity);
            }
        }else if let Some((project,profile,activity))=self.busy_context.take(){
            self.journal.insert(0,JournalEntry{id:crate::environments::model::unique_id(),time:crate::environments::model::now(),
                project,profile,kind:"Фоновая операция".into(),result:"См. итог операции".into(),detail:activity});
            self.journal_dirty=true;
        }
        if let Some(result)=completed(&mut self.port_rx){
            self.port_result=Some(result);
            self.port_refresh=Instant::now();
        }
        if self.screens.port_auto && self.tab==Tab::Ports && self.port_rx.is_none()&&
            self.port_refresh.elapsed()>=Duration::from_secs(self.settings.port_seconds){
            self.refresh_ports();
        }
        if self.last_sample.elapsed()>=Duration::from_secs(self.settings.metric_seconds){
            self.system.refresh_cpu_usage();self.system.refresh_memory();
            if !self.service.active.is_empty()||self.tab==Tab::Ports {
                self.system.refresh_processes(ProcessesToUpdate::All,true);
                self.service.sample(&self.system);
            }
            self.last_sample=Instant::now();
        }
        self.poll_data(ctx,frame);
        #[cfg(windows)] self.windows_path.tick();
    }
    fn top(&mut self,ctx:&egui::Context,frame:&mut eframe::Frame){
        egui::TopBottomPanel::top("context_bar").show(ctx,|ui|{
            ui.horizontal_wrapped(|ui|{
                ui.label("Проект");
                let mut next=self.selected;
                egui::ComboBox::from_id_salt("active_project").width(175.0)
                    .selected_text(label(&self.draft.name,"Новый проект")).show_ui(ui,|ui|{
                        for(i,p)in self.projects.iter().enumerate(){
                            let caption=if self.staged==Some(i){format!("{} · черновик",label(&p.name,"Новый проект"))}
                            else{format!("{} · {}",label(&p.name,"Без названия"),p.directory)};
                            ui.selectable_value(&mut next,i,caption);
                        }
                    });
                self.request_project(next);
                ui.label("Профиль");
                let mut next=self.profile;
                egui::ComboBox::from_id_salt("active_profile").width(155.0)
                    .selected_text(label(&self.draft.profiles[self.profile].name,"Профиль"))
                    .show_ui(ui,|ui|{for(i,p)in self.draft.profiles.iter().enumerate(){ui.selectable_value(&mut next,i,&p.name);}});
                if next!=self.profile{self.use_profile(next);}
                let dirty=self.dirty();
                if self.staged==Some(self.selected){ui.colored_label(egui::Color32::YELLOW,"Новая запись");}
                else if dirty{ui.colored_label(egui::Color32::YELLOW,"Черновик");}
                else{ui.label("Сохранено");}
                if ui.add_enabled(dirty,egui::Button::new("Изменения")).clicked(){self.screens.show_diff=true;}
                if ui.add_enabled((dirty||self.staged.is_some())&&!self.read_only(),egui::Button::new("Применить профиль").min_size(egui::vec2(148.,32.))).clicked(){
                    self.apply_draft(frame);
                }
                if ui.add_enabled(dirty,egui::Button::new("Отменить черновик").min_size(egui::vec2(148.,32.))).clicked(){self.screens.project_action=Some(ProjectAction::Discard);}
            });
            if self.read_only(){ui.colored_label(egui::Color32::YELLOW,"Только чтение: см. Настройки → Хранилище.");}
        });
    }
    fn bottom(&mut self,ctx:&egui::Context){
        egui::TopBottomPanel::bottom("status").show(ctx,|ui|{
            ui.horizontal_wrapped(|ui|{
                ui.label(if self.dirty(){"Есть изменения"}else{"Профиль"});
                ui.label(format!("{}",label(&self.draft.profiles[self.profile].name,"Профиль")));
                ui.separator();ui.label(format!("CPU {:.1}% · ОЗУ {:.0}/{:.0} MiB",
                    self.system.global_cpu_usage(),self.system.used_memory() as f64/MIB,self.system.total_memory() as f64/MIB));
                ui.separator();ui.label(format!("Задачи: {}",self.service.active.len()));
                if let Some(s)=self.tools.package_activity(){ui.spinner();ui.label(s);}
                if let Some(s)=self.environments.activity(){ui.spinner();ui.label(s);}
                if !self.status.is_empty(){ui.label(&self.status);}
            });
        });
        egui::TopBottomPanel::bottom("operation_journal").show(ctx,|ui|{
            ui.horizontal_wrapped(|ui|{
                if ui.selectable_label(self.journal_open,"Журнал операций").clicked(){self.journal_open=!self.journal_open;}
                if let Some(j)=self.journal.first(){ui.small(format!("{} · {}",j.kind,j.result));}
                if ui.button("Подробно").clicked(){self.journal_window=true;}
            });
            if self.journal_open{self.journal_table(ui,100.0);}
        });
    }

    fn path_page(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui.horizontal_wrapped(|ui| {
            #[cfg(windows)]
            ui.selectable_value(&mut self.path_page, PathPage::Windows, "PATH Windows");
            ui.selectable_value(&mut self.path_page, PathPage::Profile, "PATH профиля");
            ui.selectable_value(&mut self.path_page, PathPage::Effective, "Итоговый PATH");
        });
        ui.separator();

        match self.path_page {
            #[cfg(windows)]
            PathPage::Windows => self.windows_path.show(ui, _frame, &mut self.path_preview),
            PathPage::Profile => self.profile_path_page(ui),
            PathPage::Effective => self.effective_path_page(ui),
        }
    }

    fn profile_path_page(&mut self, ui: &mut egui::Ui) {
        ui.heading("PATH профиля проекта");
        ui.small(
            "Порядок поиска: Python venv → включённые каталоги профиля → \
            унаследованный при запуске Dev Workspace PATH (если включено наследование).",
        );
        ui.small(
            "«Применить профиль» сохранит список в локальных настройках выбранного проекта и профиля. \
            PATH Windows не изменится.",
        );

        let selection_id =
            ui.make_persistent_id(("profile_path_selection", self.selected, self.profile));
        let mut selected = ui.ctx().data_mut(|data| {
            data.get_temp::<Option<usize>>(selection_id).flatten()
        });

        let root = PathBuf::from(self.draft.directory.trim());
        let root = root.is_absolute().then_some(root);
        let profile = &mut self.draft.profiles[self.profile];
        ui.checkbox(
            &mut profile.isolated_path,
            "Не наследовать PATH процесса: только каталоги профиля и Python venv",
        );
        ui.small("Относительные пути отсчитываются от корневой папки проекта.");

        if selected.is_some_and(|row| row >= profile.paths.len()) {
            selected = None;
        }

        let (mut editor, mut below) = editor_with_preview(ui);
        let (mut lists, mut actions) = editor_columns(&mut editor);

        lists.group(|ui| {
            egui::ScrollArea::vertical()
                .id_salt(("profile_path_entries", self.selected, self.profile))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if profile.paths.is_empty() {
                        ui.label("У профиля пока нет дополнительных каталогов.");
                    }

                    for (row, entry) in profile.paths.iter_mut().enumerate() {
                        ui.push_id(("profile_path_entry", row), |ui| {
                            ui.horizontal(|ui| {
                                if ui.selectable_label(
                                    selected == Some(row),
                                    format!("{:02}", row + 1),
                                ).clicked() {
                                    selected = Some(row);
                                }

                                if ui.checkbox(&mut entry.enabled, "")
                                    .on_hover_text("Включить каталог в PATH профиля")
                                    .changed()
                                {
                                    selected = Some(row);
                                }

                                let size = egui::vec2(
                                    ui.available_width(),
                                    ui.spacing().interact_size.y,
                                );
                                let response = ui.add_sized(
                                    size,
                                    egui::TextEdit::singleline(&mut entry.directory)
                                        .desired_width(f32::INFINITY)
                                        .hint_text("Каталог профиля"),
                                );
                                if response.clicked() || response.gained_focus() {
                                    selected = Some(row);
                                }
                            });
                        });
                    }
                });
        });

        egui::ScrollArea::vertical()
            .id_salt("profile_path_actions")
            .auto_shrink([false, false])
            .show(&mut actions, |ui| {
                ui.strong("Действия профиля");
                if let Some(row) = selected {
                    ui.small(format!("Выбрана строка {}", row + 1));
                } else {
                    ui.small("Выберите строку в списке.");
                }

                let count = profile.paths.len();
                let row = selected.filter(|&row| row < count);

                if action_button(ui,row.is_some_and(|row|row>0),"В начало").clicked(){
                    if let Some(row)=row {let entry=profile.paths.remove(row);profile.paths.insert(0,entry);selected=Some(0);}
                }
                if action_button(ui, row.is_some_and(|row| row > 0), "Выше").clicked() {
                    if let Some(row) = row {
                        profile.paths.swap(row, row - 1);
                        selected = Some(row - 1);
                    }
                }
                if action_button(ui, row.is_some_and(|row| row + 1 < count), "Ниже").clicked() {
                    if let Some(row) = row {
                        profile.paths.swap(row, row + 1);
                        selected = Some(row + 1);
                    }
                }
                if action_button(ui, row.is_some(), "Удалить").clicked() {
                    if let Some(row) = row {
                        profile.paths.remove(row);
                        selected = profile.paths.len().checked_sub(1)
                            .map(|last| row.min(last));
                    }
                }
                if action_button(ui, true, "Добавить каталог").clicked() {
                    profile.paths.push(PathEntry::default());
                    selected = profile.paths.len().checked_sub(1);
                }
            });

        let target = selected.and_then(|row| profile.paths.get(row))
            .map(|entry| profile_directory(root.as_deref(), &entry.directory));
        self.path_preview.show(&mut below, target);
        ui.ctx().data_mut(|data| data.insert_temp(selection_id, selected));
    }

    fn effective_path_page(&mut self, ui: &mut egui::Ui) {
        let selection_id = ui.make_persistent_id(("effective_path_selection", self.selected, self.profile));
        let mut selected = ui.ctx().data_mut(|data| {
            data.get_temp::<Option<PathBuf>>(selection_id).flatten()
        });
        ui.horizontal(|ui|{
            ui.selectable_value(&mut self.effective_saved,false,"Черновик");
            ui.selectable_value(&mut self.effective_saved,true,"Сохранённый");
        });
        let (mut editor, mut below) = editor_with_preview(ui);
        let source=if self.effective_saved{&self.projects[self.selected]}else{&self.draft};
        let profile_id=&self.draft.profiles[self.profile].id;
        let Some(profile)=source.profiles.iter().find(|p|&p.id==profile_id) else{
            editor.label("Профиль ещё не сохранён.");self.path_preview.show(&mut below,None);return;
        };
        if self.effective_saved&&self.staged==Some(self.selected){editor.label("Проект ещё не сохранён.");self.path_preview.show(&mut below,None);return;}
        let root = match source.root() {
            Ok(root) => root,
            Err(error) => {
                editor.label(error);
                self.path_preview.show(&mut below, None);
                return;
            }
        };

        let rows = path_rows(&root, profile);
        if selected.as_ref().is_some_and(|directory| !rows.iter().any(|row| &row.dir == directory)) {
            selected = None;
        }

        egui::ScrollArea::both().id_salt("effective_path_preview")
            .auto_shrink([false, false]).show(&mut editor, |ui| {
                field(ui, "Что запустится?", &mut self.query);

                let saved = &self.projects[self.selected];
                if let Some(profile) = saved.profiles.iter().find(|p|&p.id==profile_id) {
                    let previous = saved
                        .root()
                        .and_then(|root| Resolver::new(&root, profile))
                        .and_then(|resolver| resolver.resolve(&self.query));
                    ui.label(format!("Применено: {}", resolved_text(previous)));
                } else {
                    ui.label("Применено: профиль ещё не сохранён.");
                }

                match Resolver::new(&root, profile) {
                    Ok(resolver) => {
                        let chosen = resolver.resolve(&self.query);
                        ui.label(format!("{}: {}",if self.effective_saved{"Сохранённый"}else{"Черновик"},resolved_text(chosen.clone())));

                        for candidate in resolver.candidates(&self.query) {
                            let status = if candidate.wrapper {
                                "обёртка, прямой запуск отключён"
                            } else if chosen.as_ref().ok() == Some(&candidate.file) {
                                "выбран"
                            } else {
                                "альтернатива"
                            };

                            ui.monospace(format!(
                                "{} · {} · {status}",
                                candidate.file.display(),
                                candidate.source
                            ));
                        }
                    }
                    Err(error) => {
                        ui.label(error);
                    }
                }

                ui.small(
                    "Предпросмотр относится к прямому запуску, без псевдонимов и функций оболочки.",
                );

                ui.separator();
                egui::CollapsingHeader::new("Итоговый порядок поиска")
                    .default_open(true)
                    .show(ui, |ui| {
                        let mut seen = HashSet::new();
                        egui::Grid::new("effective_path").striped(true).show(ui, |ui| {
                            for (index, row) in rows.iter().enumerate() {
                                let state = if !row.enabled {
                                    "Не участвует"
                                } else if !row.dir.is_dir() {
                                    "Каталог не найден"
                                } else if !seen.insert(path_key(&row.dir)) {
                                    "Дубликат"
                                } else {
                                    "Доступен"
                                };
                                ui.label(row.source);
                                ui.push_id(index, |ui| {
                                    if ui.selectable_label(
                                        selected.as_ref() == Some(&row.dir),
                                        egui::RichText::new(row.dir.display().to_string()).monospace(),
                                    ).clicked() {
                                        selected = Some(row.dir.clone());
                                    }
                                });
                                ui.label(state);
                                ui.end_row();
                            }
                        });
                    });
            });
        self.path_preview.show(&mut below, selected.clone().map(Ok));
        ui.ctx().data_mut(|data| data.insert_temp(selection_id, selected));
    }

    fn tools_page(&mut self, ui: &mut egui::Ui) {
        let applied = self.applied();
        self.tools.show(ui, &mut self.draft, self.profile, applied);
        if self.tools.take_path_request() {
            self.path_page = PathPage::Profile;
            self.tab = Tab::Path;
        }
    }

    fn environments_page(&mut self, ui: &mut egui::Ui) {
        use crate::environments::ui::Navigate;
        let applied = self.applied();
        self.session_ui(ui);
        self.environments.show(ui, &mut self.draft, self.profile, applied, self.tools.busy()||!self.service.active.is_empty());
        match self.environments.take_navigation() {
            Some(Navigate::Path) => { self.path_page = PathPage::Profile; self.tab = Tab::Path; }
            Some(Navigate::Tools) => self.tab = Tab::Tools,
            Some(Navigate::Ports) => { self.tab=Tab::Ports; self.screens.ports_page=1; },
            Some(Navigate::Processes) => { self.tab=Tab::Processes; self.screens.process_page=0; },
            Some(Navigate::AddProfile) => {
                self.tab=Tab::Project;self.screens.project_page=2;
                self.screens.project_action=Some(ProjectAction::NewProfile);
            }
            None => {}
        }
    }

    fn sidebar(&mut self,ctx:&egui::Context){
        let compact=self.settings.compact||ctx.screen_rect().width()<920.;
        egui::SidePanel::left("sidebar").resizable(!compact).default_width(if compact{46.0}else{165.0})
            .min_width(if compact{42.0}else{132.0}).max_width(if compact{54.0}else{260.0}).show(ctx,|ui|{
            if !compact{ui.heading("Dev Workspace");}else{ui.strong("DW");}
            ui.separator();
            for tab in Tab::ALL{if nav_button(ui,tab,self.tab==tab,compact){self.tab=tab;}}
        });
    }
}

fn load_state<T:serde::de::DeserializeOwned+Default>(storage:Option<&dyn eframe::Storage>,key:&str,errors:&mut Vec<String>)->T{
    match state::load(storage,key){Ok(v)=>v,Err(e)=>{errors.push(e);T::default()}}
}

impl eframe::App for App{
    fn update(&mut self,ctx:&egui::Context,frame:&mut eframe::Frame){
        self.poll(ctx,frame);
        if ctx.input(|i|i.viewport().close_requested())&&!self.allow_exit{
            if self.dirty()||!self.service.active.is_empty()||self.tools.busy()||self.environments.busy()||self.settings_ui.job.is_some(){
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.exit_requested=true;
            }
        }
        self.top(ctx,frame);self.sidebar(ctx);self.bottom(ctx);
        egui::CentralPanel::default().show(ctx,|ui|{
            match self.tab{
                Tab::Path=>{ui.add_enabled_ui(!self.read_only(),|ui|self.path_page(ui,frame));}
                Tab::Tools=>{ui.add_enabled_ui(!self.read_only()&&!self.environments.busy()&&self.service.active.is_empty(),|ui|self.tools_page(ui));}
                Tab::Environments=>{ui.add_enabled_ui(!self.read_only(),|ui|self.environments_page(ui));}
                Tab::Project=>self.project_page(ui,frame),
                Tab::Processes=>self.processes_page(ui),
                Tab::Ports=>self.ports_page(ui),
                Tab::Settings=>self.settings_page(ui,frame),
            }
        });
        self.show_project_dialogs(ctx,frame);
        self.show_launch_dialog(ctx);
        self.show_data_dialogs(ctx,frame);
        self.show_journal(ctx);
        if !self.read_only(){
            self.tools.save(frame);self.environments.save(frame);
            if self.service.changed{
                // Не хранить машинный неподтверждённый PID как активный после рестарта.
                let snapshot=self.service.snapshot();
                if state::save(frame,state::RUNS_KEY,&snapshot).is_ok(){self.service.changed=false;}
            }
            if self.journal_dirty&&state::save(frame,state::JOURNAL_KEY,&self.journal).is_ok(){self.journal_dirty=false;}
            if self.settings_dirty&&state::save(frame,state::APP_KEY,&self.settings).is_ok(){self.settings_dirty=false;}
        }
        if !self.service.active.is_empty()||self.path_preview.busy()||self.tools.busy()||self.environments.busy()||self.port_rx.is_some()||self.settings_ui.job.is_some(){
            ctx.request_repaint_after(Duration::from_millis(100));
        }else{ctx.request_repaint_after(Duration::from_secs(1));}
    }
}
