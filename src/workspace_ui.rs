use crate::{
    path::{
        layout::{action_button, editor_columns},
        path_key, path_rows, tool_key, venv_bin, PathEntry, Resolver,
    },
    workspace::{
        check_version, label, listening_ports, open_folder, open_terminal, process_tree,
        profile_command, PortRow, Profile, Project, Running, Task, MIB, SETTINGS_KEY,
    },
};
use eframe::egui;
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};
use sysinfo::{Pid, ProcessesToUpdate, System};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Project,
    Path,
    Tools,
    Environments,
    Processes,
    Ports,
}

impl Tab {
    const ALL: [Self; 6] = [
        Self::Project,
        Self::Path,
        Self::Tools,
        Self::Environments,
        Self::Processes,
        Self::Ports,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Project => "Проект",
            Self::Path => "PATH",
            Self::Tools => "Инструменты",
            Self::Environments => "Окружения",
            Self::Processes => "Процессы",
            Self::Ports => "Порты",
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

fn nav_button(ui: &mut egui::Ui, tab: Tab, active: bool) -> bool {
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
        ui.painter().line(points, egui::Stroke::new(1.5, color));
    }

    ui.painter().text(
        rect.left_center() + egui::vec2(36.0, 0.0),
        egui::Align2::LEFT_CENTER,
        tab.title(),
        egui::FontId::proportional(14.0),
        color,
    );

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

    query: String,
    version_args: String,
    version_rx: Option<Work<String>>,
    version_label: String,
    version_result: Option<Result<String, String>>,

    port_rx: Option<Work<Vec<PortRow>>>,
    port_result: Option<Result<Vec<PortRow>, String>>,

    running: Option<Running>,
    finished: Option<Running>,
    system: System,
    last_sample: Instant,

    status: String,

    #[cfg(windows)]
    windows_path: crate::path::windows::Editor,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut projects: Vec<Project> = cc
            .storage
            .and_then(|storage| eframe::get_value(storage, SETTINGS_KEY))
            .unwrap_or_default();

        if projects.is_empty() {
            projects.push(Project::new());
        }

        for project in &mut projects {
            project.migrate();
        }

        let draft = projects[0].clone();
        let mut system = System::new();
        system.refresh_cpu_usage();
        system.refresh_memory();

        Self {
            projects,
            draft,
            selected: 0,
            profile: 0,
            task: 0,
            tab: Tab::Project,
            path_page: PathPage::default(),

            query: "python".into(),
            version_args: "--version".into(),
            version_rx: None,
            version_label: String::new(),
            version_result: None,

            port_rx: None,
            port_result: None,

            running: None,
            finished: None,
            system,
            last_sample: Instant::now(),

            status: String::new(),

            #[cfg(windows)]
            windows_path: crate::path::windows::Editor::new(cc.storage),
        }
    }

    fn dirty(&self) -> bool {
        self.draft != self.projects[self.selected]
    }

    fn choose_project(&mut self, index: usize) {
        self.selected = index;
        self.draft = self.projects[index].clone();
        self.profile = 0;
        self.task = 0;
    }

    fn poll(&mut self) {
        if let Some(running) = self.running.as_mut() {
            match running.child.try_wait() {
                Ok(Some(status)) => {
                    self.status = format!("{}: {status}", running.owner);
                    self.finished = self.running.take();
                }
                Ok(None) => {}
                Err(error) => {
                    self.status = format!("Не удалось проверить статус: {error}");
                }
            }
        }

        if let Some(result) = completed(&mut self.version_rx) {
            self.version_result = Some(result);
        }

        if let Some(result) = completed(&mut self.port_rx) {
            self.port_result = Some(result);
        }

        if self.last_sample.elapsed() >= Duration::from_secs(1) {
            self.system.refresh_cpu_usage();
            self.system.refresh_memory();

            if self.running.is_some() || self.tab == Tab::Ports {
                self.system
                    .refresh_processes(ProcessesToUpdate::All, true);
            }

            self.last_sample = Instant::now();
        }

        #[cfg(windows)]
        self.windows_path.tick();
    }

    fn top(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        egui::TopBottomPanel::top("menu").show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                ui.menu_button("Проект", |ui| {
                    if ui
                        .add_enabled(!self.dirty(), egui::Button::new("Новый проект"))
                        .clicked()
                    {
                        self.projects.push(Project::new());
                        self.choose_project(self.projects.len() - 1);
                        self.tab = Tab::Project;
                        ui.close_menu();
                    }
                });

                ui.menu_button("Вид", |ui| {
                    for tab in Tab::ALL {
                        if ui
                            .selectable_label(self.tab == tab, tab.title())
                            .clicked()
                        {
                            self.tab = tab;
                            ui.close_menu();
                        }
                    }
                });
            });

            ui.horizontal_wrapped(|ui| {
                let dirty = self.dirty();
                let mut next = self.selected;

                ui.add_enabled_ui(!dirty, |ui| {
                    egui::ComboBox::from_id_salt("active_project")
                        .selected_text(label(&self.draft.name, "Проект без названия"))
                        .show_ui(ui, |ui| {
                            for (index, project) in self.projects.iter().enumerate() {
                                ui.selectable_value(
                                    &mut next,
                                    index,
                                    label(
                                        &project.name,
                                        &format!("Проект {}", index + 1),
                                    ),
                                );
                            }
                        });
                })
                .response
                .on_hover_text("Сначала примените или отмените черновик проекта.");

                if next != self.selected {
                    self.choose_project(next);
                }

                let mut next_profile = self.profile;
                egui::ComboBox::from_id_salt("active_profile")
                    .selected_text(label(
                        &self.draft.profiles[self.profile].name,
                        "Профиль",
                    ))
                    .show_ui(ui, |ui| {
                        for (index, profile) in self.draft.profiles.iter().enumerate() {
                            ui.selectable_value(
                                &mut next_profile,
                                index,
                                label(&profile.name, "Профиль"),
                            );
                        }
                    });

                if next_profile != self.profile {
                    self.profile = next_profile;
                    self.task = 0;
                }

                if ui
                    .add_enabled(dirty, egui::Button::new("Применить профиль"))
                    .clicked()
                {
                    self.projects[self.selected] = self.draft.clone();
                    self.status = if let Some(storage) = frame.storage_mut() {
                        eframe::set_value(storage, SETTINGS_KEY, &self.projects);
                        storage.flush();
                        "Настройки проекта применены.".into()
                    } else {
                        "Настройки применены на текущий сеанс: хранилище недоступно.".into()
                    };
                }

                if ui
                    .add_enabled(dirty, egui::Button::new("Отменить черновик"))
                    .clicked()
                {
                    self.choose_project(self.selected);
                    self.status = "Черновик проекта отменён.".into();
                }
            });
        });
    }

    fn bottom(&self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                let profile = self.projects[self.selected].profiles.get(self.profile);

                ui.label(match profile {
                    Some(profile) => format!(
                        "Следующий запуск: {}",
                        label(&profile.name, "Профиль")
                    ),
                    None => "Следующий запуск: новый профиль не применён".into(),
                });

                if let Some(running) = &self.running {
                    ui.separator();
                    ui.label(format!(
                        "Работает: {} · PID {}",
                        running.owner,
                        running.child.id()
                    ));
                }

                ui.separator();
                ui.label(format!(
                    "ПК: CPU {:.1}% · ОЗУ {:.0}/{:.0} МиБ",
                    self.system.global_cpu_usage(),
                    self.system.used_memory() as f64 / MIB,
                    self.system.total_memory() as f64 / MIB,
                ));

                if self.dirty() {
                    ui.strong("Есть черновик проекта");
                }

                if !self.status.is_empty() {
                    ui.label(&self.status);
                }
            });
        });
    }

    fn project_page(&mut self, ui: &mut egui::Ui) {
        field(ui, "Название проекта", &mut self.draft.name);
        field(
            ui,
            "Абсолютный путь к папке проекта",
            &mut self.draft.directory,
        );

        ui.horizontal_wrapped(|ui| {
            if ui.button("Открыть папку").clicked() {
                self.status = report(
                    open_folder(&self.draft),
                    "Запрос на открытие папки отправлен.",
                );
            }

            if ui
                .add_enabled(
                    !self.dirty(),
                    egui::Button::new("Открыть терминал с профилем"),
                )
                .clicked()
            {
                let project = &self.projects[self.selected];
                self.status = report(
                    open_terminal(project, &project.profiles[self.profile]),
                    "Команда терминала запущена.",
                );
            }

            if ui.button("Перейти к задачам").clicked() {
                self.tab = Tab::Processes;
            }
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
            PathPage::Windows => self.windows_path.show(ui, _frame),
            PathPage::Profile => self.profile_path_page(ui),
            PathPage::Effective => {
                egui::ScrollArea::both()
                    .id_salt("effective_path_preview")
                    .show(ui, |ui| self.effective_path_page(ui));
            }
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

        let profile = &mut self.draft.profiles[self.profile];
        ui.checkbox(
            &mut profile.isolated_path,
            "Не наследовать PATH процесса: только каталоги профиля и Python venv",
        );
        ui.small("Относительные пути отсчитываются от корневой папки проекта.");

        if selected.is_some_and(|row| row >= profile.paths.len()) {
            selected = None;
        }

        let (mut lists, mut actions) = editor_columns(ui);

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

        ui.ctx().data_mut(|data| data.insert_temp(selection_id, selected));
    }

    fn effective_path_page(&mut self, ui: &mut egui::Ui) {
        let root = match self.draft.root() {
            Ok(root) => root,
            Err(error) => {
                ui.label(error);
                return;
            }
        };

        let profile = &self.draft.profiles[self.profile];

        field(ui, "Что запустится?", &mut self.query);

        let saved = &self.projects[self.selected];
        if let Some(profile) = saved.profiles.get(self.profile) {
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
                ui.label(format!("Черновик: {}", resolved_text(chosen.clone())));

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

                egui::Grid::new("effective_path")
                    .striped(true)
                    .show(ui, |ui| {
                        for row in path_rows(&root, profile) {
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
                            ui.monospace(row.dir.display().to_string());
                            ui.label(state);
                            ui.end_row();
                        }
                    });
            });
    }

    fn tools_page(&mut self, ui: &mut egui::Ui) {
        ui.label("Имена инструментов — по одному на строку");
        ui.text_edit_multiline(&mut self.draft.profiles[self.profile].tools);
        field(
            ui,
            "Один аргумент проверки версии, например --version",
            &mut self.version_args,
        );

        let profile = &self.draft.profiles[self.profile];
        let resolver = match self
            .draft
            .root()
            .and_then(|root| Resolver::new(&root, profile))
        {
            Ok(resolver) => resolver,
            Err(error) => {
                ui.label(error);
                return;
            }
        };

        let mut seen = HashSet::new();
        let mut change_pin = None;
        let mut probe = None;

        for name in profile
            .tools
            .lines()
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            let key = tool_key(name);
            if !seen.insert(key.clone()) {
                continue;
            }

            let chosen = resolver.resolve(name);
            ui.push_id(&key, |ui| {
                ui.collapsing(
                    format!("{name} — {}", resolved_text(chosen.clone())),
                    |ui| {
                        if let Some(file) = profile.pins.get(&key) {
                            ui.monospace(format!("Закреплено: {}", file.display()));
                            if ui.button("Открепить").clicked() {
                                change_pin = Some((key.clone(), None));
                            }
                        }

                        if let Ok(file) = &chosen {
                            if ui
                                .add_enabled(
                                    self.version_rx.is_none(),
                                    egui::Button::new("Проверить версию"),
                                )
                                .clicked()
                            {
                                probe = Some((name.to_owned(), file.clone()));
                            }
                        }

                        for candidate in resolver.candidates(name) {
                            ui.horizontal_wrapped(|ui| {
                                let state = if candidate.wrapper {
                                    "обёртка, прямой запуск отключён"
                                } else if chosen.as_ref().ok() == Some(&candidate.file) {
                                    "выбран"
                                } else {
                                    "альтернатива"
                                };

                                ui.monospace(format!(
                                    "{} · {state}",
                                    candidate.file.display()
                                ));

                                if !candidate.wrapper && ui.button("Закрепить").clicked() {
                                    change_pin =
                                        Some((key.clone(), Some(candidate.file)));
                                }
                            });
                        }
                    },
                );
            });
        }

        if let Some((key, value)) = change_pin {
            let pins = &mut self.draft.profiles[self.profile].pins;
            match value {
                Some(file) => {
                    pins.insert(key, file);
                }
                None => {
                    pins.remove(&key);
                }
            }
        }

        if let Some((name, file)) = probe {
            self.version_label = format!("{name} · {}", file.display());
            self.version_result = None;

            let command = file
                .to_str()
                .ok_or_else(|| "Путь не представим как текст.".to_owned())
                .and_then(|file| {
                    profile_command(
                        &self.draft,
                        &self.draft.profiles[self.profile],
                        file,
                        &self.version_args,
                    )
                });

            match command {
                Ok(command) => {
                    self.version_rx =
                        Some(background(move || check_version(command)));
                }
                Err(error) => {
                    self.version_result = Some(Err(error));
                }
            }
        }

        if self.version_rx.is_some() {
            ui.label(format!("Проверяется: {}", self.version_label));
        }

        if let Some(result) = &self.version_result {
            let text = match result {
                Ok(text) | Err(text) => text,
            };
            ui.label(format!("{}: {text}", self.version_label));
        }

        ui.small(
            "Поиск не запускает файлы. Проверка версии запускает выбранный файл с окружением черновика.",
        );
    }

    fn environments_page(&mut self, ui: &mut egui::Ui) {
        if ui.button("Добавить профиль").clicked() {
            self.draft.profiles.push(Profile::named("Новый профиль"));
            self.profile = self.draft.profiles.len() - 1;
            self.task = 0;
        }

        let root = self.draft.root().ok();
        let profile = &mut self.draft.profiles[self.profile];

        field(ui, "Имя профиля", &mut profile.name);
        field(
            ui,
            "Рабочая папка (пусто — папка проекта)",
            &mut profile.workdir,
        );
        field(
            ui,
            "Папка Python venv, например .venv",
            &mut profile.venv,
        );

        if let Some(root) = root {
            if !profile.venv.trim().is_empty() {
                let venv = root.join(profile.venv.trim());
                let status = if venv.join("pyvenv.cfg").is_file()
                    && venv_bin(&venv).is_dir()
                {
                    "Структура venv найдена"
                } else {
                    "Нет pyvenv.cfg или каталога bin / Scripts"
                };
                ui.label(format!("{status}: {}", venv.display()));
            }
        }

        ui.label("Переменные: ИМЯ=значение, по одной на строку");
        ui.text_edit_multiline(&mut profile.variables);

        ui.separator();
        ui.heading("Терминал");
        field(
            ui,
            "Программа терминала (пусто — значение по умолчанию)",
            &mut profile.terminal,
        );
        field(
            ui,
            "Аргументы терминала, по одному на строку",
            &mut profile.terminal_args,
        );

        ui.separator();
        ui.heading("Порты для наблюдения");
        ui.label("Номера TCP-портов через запятую, например 3000, 5173, 8080");
        ui.text_edit_singleline(&mut profile.ports);
    }

    fn processes_page(&mut self, ui: &mut egui::Ui) {
        ui.heading("Задачи профиля");

        let tasks = &mut self.draft.profiles[self.profile].tasks;
        if tasks.is_empty() {
            tasks.push(Task::default());
        }

        ui.horizontal_wrapped(|ui| {
            if ui.button("Добавить задачу").clicked() {
                tasks.push(Task {
                    name: format!("Задача {}", tasks.len() + 1),
                    ..Task::default()
                });
                self.task = tasks.len() - 1;
            }

            if tasks.len() > 1 && ui.button("Удалить выбранную задачу").clicked() {
                tasks.remove(self.task.min(tasks.len() - 1));
                self.task = self.task.min(tasks.len() - 1);
            }
        });

        let mut selected_task = self.task.min(tasks.len() - 1);
        egui::ComboBox::from_id_salt("task_selector")
            .selected_text(label(&tasks[selected_task].name, "Задача"))
            .show_ui(ui, |ui| {
                for (index, task) in tasks.iter().enumerate() {
                    ui.selectable_value(
                        &mut selected_task,
                        index,
                        label(&task.name, &format!("Задача {}", index + 1)),
                    );
                }
            });
        self.task = selected_task;

        let task = &mut tasks[self.task];
        field(ui, "Название задачи", &mut task.name);
        field(ui, "Программа", &mut task.program);
        ui.label("Аргументы — по одному на строку");
        ui.text_edit_multiline(&mut task.args);

        let launch = !self.dirty() && self.running.is_none();
        if ui
            .add_enabled(launch, egui::Button::new("Запустить задачу"))
            .clicked()
        {
            let project = &self.projects[self.selected];
            let profile = &project.profiles[self.profile];
            let task = &profile.tasks[self.task];

            let command = profile_command(project, profile, &task.program, &task.args);
            match command {
                Ok(command) => {
                    let owner = label(&task.name, &task.program);
                    match Running::spawn(command, owner) {
                        Ok(running) => {
                            self.running = Some(running);
                            self.finished = None;
                            self.status = "Задача запущена.".into();
                        }
                        Err(error) => self.status = error,
                    }
                }
                Err(error) => self.status = error,
            }
        }

        if self.dirty() {
            ui.small("Сначала примените изменения проекта, чтобы запускать сохранённую задачу.");
        }

        if let Some(running) = self.running.as_mut() {
            ui.separator();
            ui.heading("Активный процесс");
            ui.label(format!("{} · PID {}", running.owner, running.child.id()));

            if ui.button(running.stop_label()).clicked() {
                self.status = match running.stop() {
                    Ok(()) => "Запрошено прерывание процесса.".into(),
                    Err(error) => format!("Не удалось прервать процесс: {error}"),
                };
            }

            ui.label("Вывод stdout и stderr:");
            egui::ScrollArea::vertical()
                .max_height(220.0)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.monospace(running.output());
                });

            if let Ok(root_pid) = usize::try_from(running.child.id()) {
                let pid = Pid::from_u32(root_pid as u32);
                ui.separator();
                ui.label("Дерево процессов:");

                for (pid, depth) in process_tree(&self.system, pid) {
                    if let Some(process) = self.system.process(pid) {
                        ui.label(format!(
                            "{}{} · PID {} · ОЗУ {:.1} МиБ",
                            "  ".repeat(depth),
                            process.name().to_string_lossy(),
                            pid,
                            process.memory() as f64 / MIB,
                        ));
                    }
                }
            }
        } else if let Some(finished) = self.finished.as_ref() {
            ui.separator();
            ui.heading("Последний процесс");
            ui.label(format!(
                "{} · PID {}",
                finished.owner,
                finished.child.id()
            ));
            ui.label("Последний вывод:");
            egui::ScrollArea::vertical()
                .max_height(180.0)
                .show(ui, |ui| {
                    ui.monospace(finished.output());
                });
        } else {
            ui.separator();
            ui.label("Запущенных задач нет.");
        }
    }

    fn ports_page(&mut self, ui: &mut egui::Ui) {
        let configured = self.projects[self.selected].profiles[self.profile]
            .ports
            .split(',')
            .filter_map(|part| part.trim().parse::<u16>().ok())
            .collect::<HashSet<_>>();

        ui.heading("TCP-порты");
        ui.label("Просмотр выполняется для текущего пользователя ОС.");

        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(self.port_rx.is_none(), egui::Button::new("Обновить список"))
                .clicked()
            {
                self.port_result = None;
                self.port_rx = Some(background(listening_ports));
            }

            if self.port_rx.is_some() {
                ui.spinner();
                ui.label("Получение списка портов…");
            }
        });

        if self.dirty() {
            ui.small("Показаны настройки сохранённого профиля; черновик ещё не применён.");
        }

        let Some(result) = &self.port_result else {
            ui.label("Нажмите «Обновить список», чтобы получить текущий список TCP-портов.");
            return;
        };

        let rows = match result {
            Ok(rows) => rows,
            Err(error) => {
                ui.label(format!("Не удалось получить список портов: {error}"));
                return;
            }
        };

        if rows.is_empty() {
            ui.label("Открытых TCP-портов для прослушивания не найдено.");
            return;
        }

        egui::Grid::new("ports_grid")
            .striped(true)
            .show(ui, |ui| {
                ui.strong("Адрес");
                ui.strong("Порт");
                ui.strong("PID");
                ui.strong("Отметка профиля");
                ui.end_row();

                for row in rows {
                    ui.monospace(row.address.ip().to_string());
                    ui.monospace(row.address.port().to_string());
                    ui.label(if row.pids.is_empty() {
                        "не определён".into()
                    } else {
                        row.pids
                            .iter()
                            .map(u32::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    });
                    ui.label(if configured.contains(&row.address.port()) {
                        "указан в профиле"
                    } else {
                        ""
                    });
                    ui.end_row();
                }
            });

        ui.small(
            "Список портов — снимок на момент обновления. Он сам по себе не определяет, какое приложение открыло порт.",
        );
    }

    fn sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("sidebar")
            .resizable(false)
            .default_width(184.0)
            .show(ctx, |ui| {
                ui.heading("Dev Workspace");
                ui.separator();

                for tab in Tab::ALL {
                    if nav_button(ui, tab, self.tab == tab) {
                        self.tab = tab;
                    }
                }

                ui.with_layout(
                    egui::Layout::bottom_up(egui::Align::LEFT),
                    |ui| {
                        ui.separator();
                        ui.small("Настройки применяются отдельно от черновика.");
                    },
                );
            });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.poll();
        self.top(ctx, frame);
        self.sidebar(ctx);
        self.bottom(ctx);

        egui::CentralPanel::default().show(ctx, |ui| {
            if self.tab == Tab::Path {
                self.path_page(ui, frame);
            } else {
                egui::ScrollArea::vertical().show(ui, |ui| match self.tab {
                    Tab::Project => self.project_page(ui),
                    Tab::Path => unreachable!(),
                    Tab::Tools => self.tools_page(ui),
                    Tab::Environments => self.environments_page(ui),
                    Tab::Processes => self.processes_page(ui),
                    Tab::Ports => self.ports_page(ui),
                });
            }
        });

        if self.running.is_some()
            || self.version_rx.is_some()
            || self.port_rx.is_some()
        {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }
}
