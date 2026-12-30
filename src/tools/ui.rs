//! Интерфейс каталога инструментов. Системные операции отделены от черновика профиля.
use crate::{
    background::Background,
    path::{layout::child, scanner::FileKind},
    tools::{catalog::{self, Item}, detection::{self, Input, Inventory, Tool},
        packages::{Action, Manager, Request}, versions::Probes, management::{Management, Section}, presentation::{self,Tone}, providers::OperationState},
    workspace::Project,
};
use eframe::egui;
use std::path::PathBuf;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum DetailTab { #[default] Overview, Versions, Path, Management }

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum StatusFilter { #[default] All, Found, Updates, NotFound, Active, Unverified, Required }
impl StatusFilter {
    fn title(self) -> &'static str { match self {
        Self::All=>"Все состояния",Self::Found=>"Найденные",Self::Updates=>"Есть обновление",Self::NotFound=>"Не найденные",Self::Active=>"Активные",Self::Unverified=>"Версия не проверена",Self::Required=>"Требования профиля"
    }}
}

pub(crate) struct Page {
    detail_tab: DetailTab,
    status_filter: StatusFilter,
    category_width: f32,
    detail_width: f32,
    footer_open: bool,
    location: Option<PathBuf>,
    other_provider: bool,
    management: Management,
    selected: String,
    category: &'static str,
    search: String,
    input: Option<Input>,
    inventory: Option<Result<Inventory, String>>,
    scan: Option<(Input, Background<Inventory>)>,
    refresh: bool,
    packages: Manager,
    packages_started: bool,
    probes: Probes,
    args: String,
    probe_profile: bool,
    manual_file: String,
    package_index: usize,
    install_version: String,
    uninstall_version: Option<String>,
    confirm: Option<Request>,
    confirm_ack: bool,
    message: String,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            management: Management::default(),
            detail_tab: DetailTab::Overview,
            status_filter: StatusFilter::All,
            category_width: 164.0,
            detail_width: 345.0,
            footer_open: false,
            location: None,
            other_provider: false,
            selected: "gcc".into(),
            category: "Все направления",
            search: String::new(),
            input: None,
            inventory: None,
            scan: None,
            refresh: true,
            packages: Manager::default(),
            packages_started: false,
            probes: Probes::default(),
            args: "--version".into(),
            probe_profile: true,
            manual_file: String::new(),
            package_index: 0,
            install_version: String::new(),
            uninstall_version: None,
            confirm: None,
            confirm_ack: false,
            message: String::new(),
        }
    }
}

impl Page {
    pub fn new(storage: Option<&dyn eframe::Storage>) -> Self {
        Self { management: Management::new(storage), ..Self::default() }
    }
    pub fn save(&mut self, frame: &mut eframe::Frame) { self.management.save(frame); }
    pub fn take_path_request(&mut self) -> bool { std::mem::take(&mut self.management.jump_path) }
    fn items(project: &Project, index: usize) -> Vec<Item> {
        let p = &project.profiles[index];
        let custom = format!("{}\n{}", p.tools, p.requirements.keys().cloned().collect::<Vec<_>>().join("\n"));
        catalog::items(&custom)
    }
    pub fn busy(&self) -> bool {
        self.scan.is_some() || self.packages.busy() || self.probes.busy() || self.management.queue.busy()
    }

    pub fn package_activity(&self) -> Option<&str> {
        if self.management.queue.busy() { Some("Операция менеджера пакетов") } else { self.packages.job_label() }
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        if let Some((input, result)) = self.scan.as_ref().and_then(|(input, job)| {
            job.poll().map(|result| (input.clone(), result))
        }) {
            self.scan = None;
            if self.input.as_ref() == Some(&input) && !self.refresh {
                self.inventory = Some(result);
            }
        }
        self.probes.poll(ctx);
        if self.management.queue.poll(ctx) {
            self.refresh_inventory();
            self.probes.invalidate();
            #[cfg(windows)]
            self.packages.list(ctx, false);
        }
        if self.packages.poll(ctx) {
            self.refresh = true;
            self.inventory = None;
            self.probes.invalidate();
        }
    }

    pub fn invalidate(&mut self) {
        self.refresh_inventory();
        self.probes.invalidate();
        self.confirm = None;
        self.confirm_ack = false;
        self.management.invalidate_confirmation();
    }
    pub fn readiness(&self, project: &Project, index: usize) -> String {
        if self.input.as_ref() != Some(&Input::new(project,index)) || self.scan.is_some() {
            return "Не проверено".into();
        }
        let Some(Ok(inv)) = &self.inventory else { return "Не проверено".into(); };
        let req = &project.profiles[index].requirements;
        let matched = req.iter().filter(|(k,v)| crate::tools::diagnostics::requirement_status(k.as_str(),inv.tools.get(*k),v.as_str(),&self.probes).1).count();
        format!("Требования: {matched}/{}",req.len())
    }
    fn refresh_inventory(&mut self) {
        self.inventory = None;
        self.refresh = true;
    }

    fn set_selection(&mut self, item: &Item) {
        self.management.reset_selection();
        self.location = None;
        self.other_provider = false;
        self.selected = item.key();
        self.args.clone_from(&item.args);
        self.manual_file.clear();
        self.package_index = 0;
        self.install_version.clear();
        self.uninstall_version = None;
        self.message.clear();
    }

    fn update_inventory(&mut self, ui: &egui::Ui, project: &Project, index: usize) {
        let input = Input::new(project, index);
        if self.input.as_ref() != Some(&input) {
            if self.input.as_ref().is_some_and(|old| {
                old.directory != input.directory
                    || old.profile.paths != input.profile.paths
                    || old.profile.venv != input.profile.venv
                    || old.profile.variables != input.profile.variables
                    || old.profile.workdir != input.profile.workdir
                    || old.profile.isolated_path != input.profile.isolated_path
                    || old.profile.pins != input.profile.pins
            }) {
                self.probes.invalidate();
            }
            self.invalidate();
            self.input = Some(input);
        }
        if self.refresh && self.scan.is_none() {
            if let Some(input) = self.input.clone() {
                let request = input.clone();
                self.scan = Some((input, Background::start(ui.ctx(), move || {
                    detection::scan(&request)
                })));
                self.refresh = false;
            }
        }
        #[cfg(windows)]
        if !self.packages_started {
            self.packages_started = true;
            // Не принимаем соглашения автоматически при первом открытии.
            self.packages.list(ui.ctx(), false);
        }
    }

    fn found_tool(&self, item: &Item) -> Option<&Tool> {
        self.inventory.as_ref()?.as_ref().ok()?.tools.get(&item.key())
    }

    fn status(&self, item: &Item) -> &'static str {
        let tool = self.found_tool(item);
        if tool.is_some_and(Tool::found) {
            return "Найден";
        }
        if item.packages.iter().any(|package| self.packages.registered(package.id)
            .is_some_and(|rows| !rows.is_empty())) {
            return "Пакет установлен";
        }
        if self.scan.is_some() || self.inventory.is_none() {
            return "Поиск…";
        }
        if self.inventory.as_ref().is_some_and(Result::is_err) {
            return "Не проверен";
        }
        if !item.packages.is_empty() && item.packages.iter().all(|package| {
            self.packages.registered(package.id).is_some()
        }) {
            "Не найден в PATH / WinGet"
        } else {
            "Не найден в каталогах"
        }
    }

    /// Источник состояния — инвентаризация и реестр пакетов, а не предполагаемая версия CLI.
    fn installed(&self, item: &Item) -> bool {
        self.found_tool(item).is_some_and(Tool::found)
            || item.packages.iter().any(|p| self.packages.registered(p.id).is_some_and(|r| !r.is_empty()))
    }

    fn has_update(&self, item: &Item) -> bool {
        item.packages.iter().any(|p| self.packages.registered(p.id)
            .is_some_and(|rows| rows.iter().any(|row| row.available.is_some())))
    }

    fn status_tone(&self, item: &Item) -> Tone {
        if self.has_update(item) { Tone::Warning }
        else if self.installed(item) { Tone::Good }
        else { Tone::Neutral }
    }

    fn operations_allowed(&self) -> bool {
        !self.packages.busy() && !self.probes.busy() && !self.management.queue.busy()
            && !self.management.confirming() && self.confirm.is_none()
    }

    pub fn show(&mut self, ui: &mut egui::Ui, project: &mut Project, index: usize, applied: bool) {
        self.poll(ui.ctx());
        ui.horizontal_wrapped(|ui| {
            ui.heading("Инструменты");
            if self.scan.is_some() { ui.spinner(); ui.small("Поиск файлов…"); }
            if presentation::action(ui, self.scan.is_none() && self.operations_allowed(), "Проверить файлы", 140.0).clicked() {
                self.refresh_inventory();
                self.probes.invalidate();
            }
            #[cfg(windows)]
            if presentation::action(ui, self.operations_allowed(), "Обновить WinGet", 140.0)
                .on_hover_text("Запросить пакеты и принять соглашение источника winget.").clicked() {
                self.packages.list(ui.ctx(), true);
                self.packages_started = true;
            }
        });
        let section_before=self.management.section;
        self.management.nav(ui);
        if self.management.section!=section_before{self.status_filter=StatusFilter::All;}
        self.update_inventory(ui, project, index);
        let blocked = self.packages.busy() || self.probes.busy() || self.confirm.is_some();
        let queue_before=self.management.queue.busy();
        self.management.confirmation(ui.ctx(), blocked);
        if !queue_before&&self.management.queue.busy(){self.footer_open=true;}

        // Основная область и нижний журнал независимы: раскрытие журнала не
        // перекрывает карточку и не блокирует работу с остальными разделами.
        let size = ui.available_size().max(egui::Vec2::ZERO);
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let footer_h = if self.footer_open { (rect.height() * 0.38_f32).clamp(0.0_f32, 240.0_f32).max(35.0_f32) }
            else { 35.0 };
        let split = (rect.bottom() - footer_h).max(rect.top());
        let content_rect = egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), (split - 4.0).max(rect.top())));
        let footer_rect = egui::Rect::from_min_max(egui::pos2(rect.left(), split), rect.max);
        let mut content = child(ui, "tools_content", content_rect);
        let mut footer = child(ui, "tools_footer", footer_rect);

        if matches!(self.management.section, Section::Bundles | Section::Profile) {
            let inventory = self.inventory.as_ref().and_then(|r| r.as_ref().ok());
            let blocked = !self.operations_allowed();
            egui::ScrollArea::vertical().id_salt(("tool_management_pages", self.management.section as u8))
                .auto_shrink([false, false]).show(&mut content, |ui| {
                match self.management.section {
                    Section::Bundles => self.management.bundles(ui, project, index, inventory, &self.packages, &self.probes, blocked),
                    Section::Profile => self.management.profile(ui, project, index, inventory, &self.packages, &mut self.probes, blocked, applied),
                    _ => {}
                }
            });
            if let Some(name) = self.management.jump.take() {
                self.management.section = Section::Catalog;
                self.category = "Все направления";
                self.status_filter = StatusFilter::All;
                self.search.clear();
                if let Some(item) = Self::items(project,index).into_iter().find(|i|i.key()==name) {
                    self.set_selection(&item);
                    self.detail_tab = DetailTab::Overview;
                }
            }
        } else {
            self.catalog_page(&mut content, project, index);
        }
        self.operations_panel(&mut footer);
        self.confirmation(ui.ctx());
    }

    fn catalog_page(&mut self, ui: &mut egui::Ui, project: &mut Project, index: usize) {
        let items = Self::items(project, index);
        let mut categories = vec!["Все направления"];
        for item in &items {
            if !categories.contains(&item.category) { categories.push(item.category); }
        }
        if !categories.contains(&self.category) { self.category = "Все направления"; }
        let wide = ui.available_width() >= 740.0;
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.search)
                .desired_width(220.0).hint_text("Название, команда, пакет…"));
            if !self.search.is_empty() && ui.button("Очистить").clicked() { self.search.clear(); }
            if !wide {
                egui::ComboBox::from_id_salt("narrow_category").selected_text(self.category).show_ui(ui, |ui| {
                    for category in &categories { ui.selectable_value(&mut self.category, *category, *category); }
                });
            }
            egui::ComboBox::from_id_salt("tool_status_filter").selected_text(self.status_filter.title()).show_ui(ui, |ui| {
                for filter in [StatusFilter::All, StatusFilter::Found, StatusFilter::Updates, StatusFilter::NotFound,StatusFilter::Active,StatusFilter::Unverified,StatusFilter::Required] {
                    ui.selectable_value(&mut self.status_filter, filter, filter.title());
                }
            });
        });
        ui.collapsing("Пользовательские команды профиля", |ui| {
            ui.small("По одной команде на строке; сохранение через «Применить профиль».");
            ui.add(egui::TextEdit::multiline(&mut project.profiles[index].tools)
                .desired_rows(3).desired_width(f32::INFINITY));
        });
        let size = ui.available_size().max(egui::Vec2::ZERO);
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());

        // На маленьком окне слои переходят в две вертикальные области; иначе
        // регулируемые границы сохраняют место и для центрального списка, и для инспектора.
        let mut list_rect = rect;
        let mut detail_rect = rect;
        if wide {
            let max_category = (rect.width() - 550.0_f32).clamp(110.0_f32, 260.0_f32);
            self.category_width = self.category_width.clamp(110.0, max_category);
            let x = rect.left() + self.category_width;
            self.category_width += Self::drag_divider(ui, rect, x, "tool_category_divider");
            self.category_width = self.category_width.clamp(110.0, max_category);
            let x = rect.left() + self.category_width;
            let category_rect = egui::Rect::from_min_max(rect.min, egui::pos2(x - 3.0, rect.bottom()));
            let mut nav = child(ui, "tool_categories", category_rect);
            egui::ScrollArea::vertical().id_salt("tool_categories_scroll").auto_shrink([false,false]).show(&mut nav, |ui| {
                ui.strong("Направления");
                ui.separator();
                for category in &categories {
                    let count = items.iter().filter(|item| {
                        (*category == "Все направления" || item.category == *category)
                            && (self.management.section != Section::Installed || self.installed(item))
                    }).count();
                    let mut button=egui::Button::new(format!("{category} ({count})")).truncate();
                    if self.category==*category {button=button.fill(ui.visuals().selection.bg_fill);}
                    if ui.add_sized([ui.available_width(), 32.0], button).on_hover_text(*category).clicked() {
                        self.category = *category;
                    }
                }
            });
            list_rect.min.x = x + 4.0;
        }
        let remaining = list_rect.width();
        if remaining >= 540.0 {
            let max_detail = (remaining - 192.0).max(260.0);
            self.detail_width = self.detail_width.clamp(260.0, max_detail);
            let x = rect.right() - self.detail_width;
            self.detail_width -= Self::drag_divider(ui, rect, x, "tool_inspector_divider");
            self.detail_width = self.detail_width.clamp(260.0, max_detail);
            let x = rect.right() - self.detail_width;
            list_rect.max.x = x - 4.0;
            detail_rect.min.x = x + 4.0;
        } else {
            let mid = rect.top() + rect.height() * 0.39;
            list_rect.max.y = mid.max(rect.top());
            detail_rect.min.y = (mid + 5.0).min(rect.bottom());
        }
        let filter = self.search.trim().to_lowercase();
        let visible: Vec<_> = items.iter().filter(|item| {
            (self.management.section != Section::Installed || self.installed(item))
                && (self.category == "Все направления" || item.category == self.category)
                && (match self.status_filter {
                    StatusFilter::All => true, StatusFilter::Found => self.installed(item),
                    StatusFilter::Updates => self.has_update(item),
                    StatusFilter::NotFound => !self.installed(item) && self.inventory.as_ref().is_some_and(Result::is_ok),
                    StatusFilter::Active=>self.found_tool(item).is_some_and(|t|t.active.is_some()),
                    StatusFilter::Required=>project.profiles[index].requirements.contains_key(&item.key()),
                    StatusFilter::Unverified=>self.found_tool(item).and_then(|t|t.active.as_ref().or(t.path_candidate.as_ref())).is_some_and(|f|self.probes.get(f).is_none()),
                })
                && (filter.is_empty() || item.name.to_lowercase().contains(&filter)
                    || item.command.to_lowercase().contains(&filter)
                    || item.description.to_lowercase().contains(&filter)
                    || item.packages.iter().any(|p|p.id.to_lowercase().contains(&filter)))
        }).collect();
        if !visible.iter().any(|item| item.key() == self.selected) {
            if let Some(item) = visible.first() { self.set_selection(item); }
        }
        let mut list = child(ui, "tool_catalog", list_rect);
        let mut detail = child(ui, "tool_inspector", detail_rect);
        list.strong(format!("Инструменты: {}", visible.len()));
        list.separator();
        let mut next = None;
        egui::ScrollArea::vertical().id_salt("catalog_items").auto_shrink([false,false]).show(&mut list, |ui| {
            if visible.is_empty() { ui.label("Нет инструментов, подходящих под фильтры."); }
            for item in &visible {
                let key = item.key();
                let found = self.found_tool(item);
                let active = found.and_then(|t| t.active.as_ref().or(t.path_candidate.as_ref()));
                let version = active.and_then(|file|self.probes.get(file));
                let caption = if version.is_some() { presentation::version_caption(version) } else { String::new() };
                let title = if caption.is_empty() { item.name.clone() } else { format!("{} · {caption}", item.name) };
                ui.push_id(&key, |ui| {
                    let mut button=egui::Button::new(title).truncate();
                    if self.selected==key {button=button.fill(ui.visuals().selection.bg_fill);}
                    if ui.add_sized([ui.available_width(), 30.0],button).on_hover_text(format!("{} — {}", item.command, item.description)).clicked() {
                        next = Some((**item).clone());
                    }
                    ui.horizontal_wrapped(|ui| {
                        presentation::status(ui, self.status(item), self.status_tone(item));
                        if self.has_update(item) { presentation::status(ui, "Обновление", Tone::Warning); }
                        if project.profiles[index].pins.contains_key(&key) { presentation::status(ui, "Закреплён", Tone::Info); }
                    });
                    ui.separator();
                });
            }
        });
        if let Some(item) = next { if self.selected != item.key() { self.set_selection(&item); } }
        if let Some(item) = visible.iter().find(|item|item.key()==self.selected) {
            egui::ScrollArea::vertical().id_salt(("tool_details", item.key())).auto_shrink([false,false])
                .show(&mut detail, |ui| self.details(ui, project, index, item));
        } else {
            detail.label("Выберите инструмент или измените фильтры.");
        }
    }

    fn drag_divider(ui: &mut egui::Ui, rect: egui::Rect, x: f32, id: &'static str) -> f32 {
        let hit = egui::Rect::from_min_max(egui::pos2(x-3.0,rect.top()),egui::pos2(x+3.0,rect.bottom()));
        let response = ui.interact(hit, ui.id().with(id), egui::Sense::drag())
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        let stroke = if response.hovered() || response.dragged() { ui.visuals().widgets.hovered.bg_stroke }
            else { ui.visuals().widgets.noninteractive.bg_stroke };
        ui.painter().line_segment([egui::pos2(x,rect.top()),egui::pos2(x,rect.bottom())],stroke);
        if response.dragged() { ui.input(|i|i.pointer.delta().x) } else { 0.0 }
    }

    fn details(&mut self, ui: &mut egui::Ui, project: &mut Project, index: usize, item: &Item) {
        let tool = self.found_tool(item).cloned().unwrap_or_default();
        let key = item.key();
        let pin = project.profiles[index].pins.get(&key).cloned();
        ui.heading(&item.name);
        ui.monospace(&item.command);
        ui.horizontal_wrapped(|ui| {
            presentation::status(ui, self.status(item), self.status_tone(item));
            if tool.path_candidate.is_some() { presentation::status(ui, "В PATH", Tone::Info); }
            if pin.is_some() { presentation::status(ui, "Закреплён", if tool.pin_error.is_some(){Tone::Error}else{Tone::Info}); }
            if self.has_update(item) { presentation::status(ui, "Обновление", Tone::Warning); }
        });
        ui.horizontal_wrapped(|ui| {
            for (tab, label) in [(DetailTab::Overview,"Обзор"),(DetailTab::Versions,"Версии"),
                (DetailTab::Path,"PATH"),(DetailTab::Management,"Управление")] {
                ui.selectable_value(&mut self.detail_tab, tab, label);
            }
        });
        ui.separator();
        // Не предполагаем, что найденный alias содержит установленный CLI.
        if let Some(error) = &tool.pin_error { presentation::status(ui, error, Tone::Error); }
        match self.detail_tab {
            DetailTab::Overview => {
                ui.label(item.description);
                if !item.note.is_empty() { ui.small(item.note); }
                if let Some(Ok(inventory)) = &self.inventory {
                    if let Some(error) = &inventory.profile_error { ui.small(error); }
                }
                if let Some(Err(error)) = &self.inventory { presentation::status(ui,error,Tone::Error); }
                ui.separator();
                ui.strong("Активная версия");
                let active = tool.active.as_ref().or(tool.path_candidate.as_ref());
                if let Some(file) = active {
                    presentation::version_label(ui,self.probes.get(file));
                    ui.label(file.display().to_string());
                    if presentation::action(ui,true,"Открыть версии",150.0).clicked() {
                        self.location = Some(file.clone()); self.detail_tab = DetailTab::Versions;
                    }
                } else { ui.small("Нет активного файла в профиле."); }
                ui.separator();
                ui.strong("Требования профиля");
                if let Some(required) = project.profiles[index].requirements.get(&key) {
                    ui.label(format!("Требуемая версия: {required}"));
                    let (status,ok) = crate::tools::diagnostics::requirement_status(&key,self.found_tool(item),required,&self.probes);
                    presentation::status(ui,status,presentation::requirement_tone(status,ok));
                } else if crate::tools::passport::valid_tool(&key)
                    && presentation::action(ui,true,"Добавить требование",170.0).clicked() {
                    project.profiles[index].requirements.entry(key.clone()).or_insert("*".into());
                }
                ui.separator();
                ui.label(format!("Расположений: {}", tool.locations.iter().filter(|l|l.detected()).count()));
                let mut packages = std::collections::BTreeSet::new();
                for package in item.packages {
                    if let Some(rows) = self.packages.registered(package.id) {
                        for row in rows {
                            let line = format!("{} — {}",package.title,row.version.as_deref().unwrap_or("версия неизвестна"));
                            if packages.insert(line.clone()) { ui.small(format!("Пакет: {line}")); }
                        }
                    }
                }
                if presentation::action(ui,true,"Управление пакетами",170.0).clicked() { self.detail_tab=DetailTab::Management; }
            }
            DetailTab::Versions => self.versions_panel(ui,project,index,item,&tool,pin.as_ref()),
            DetailTab::Path => self.path_panel(ui,project,index,item,&tool,pin.as_ref()),
            DetailTab::Management => {
                let winget = cfg!(windows) && !item.packages.is_empty();
                let other = !crate::tools::providers::recipes(&key).is_empty();
                if winget && other {
                    ui.horizontal_wrapped(|ui| {
                        ui.selectable_value(&mut self.other_provider,false,"WinGet");
                        ui.selectable_value(&mut self.other_provider,true,"Другие менеджеры");
                    });
                } else { self.other_provider = other && !winget; }
                if self.other_provider {
                    let blocked = !self.operations_allowed();
                    let inventory = self.inventory.as_ref().and_then(|r|r.as_ref().ok());
                    self.management.provider_panel(ui,project,index,item,inventory,blocked);
                } else if winget {
                    self.package_panel(ui,item);
                } else {
                    ui.label("Нет настроенного пакетного рецепта. Зарегистрируйте файл во вкладке «Версии».");
                }
            }
        }
        if !self.message.is_empty() { ui.separator(); ui.label(&self.message); }
    }

    fn versions_panel(&mut self, ui: &mut egui::Ui, project:&mut Project,index:usize,item:&Item,tool:&Tool,pin:Option<&PathBuf>) {
        let preferred = tool.active.as_ref().or(tool.path_candidate.as_ref());
        if !self.location.as_ref().is_some_and(|file|tool.locations.iter().any(|l|&l.file==file)) {
            self.location = preferred.filter(|p|tool.locations.iter().any(|l|&l.file==*p)).cloned()
                .or_else(||tool.locations.first().map(|l|l.file.clone()));
        }
        let mut chosen = None;
        ui.strong("Обнаруженные файлы");
        if tool.locations.is_empty() { ui.small("Файлы не найдены или ещё проверяются."); }
        egui::ScrollArea::horizontal().id_salt("versions_table_scroll").show(ui,|ui|{
            egui::Grid::new("versions_table").striped(true).spacing([12.0,6.0]).show(ui,|ui|{
                ui.strong("Версия"); ui.strong("Расположение"); ui.strong("Источник"); ui.strong("Состояние"); ui.end_row();
                for location in &tool.locations {
                    let result = self.probes.get(&location.file);
                    let selected = self.location.as_ref()==Some(&location.file);
                    let caption = presentation::version_caption(result);
                    if ui.selectable_label(selected,caption).on_hover_text(location.file.display().to_string()).clicked() {
                        chosen=Some(location.file.clone());
                    }
                    let short=location.file.parent().map(|p|{
                        let parts:Vec<_>=p.components().rev().take(2).map(|c|c.as_os_str().to_string_lossy().into_owned()).collect();
                        parts.into_iter().rev().collect::<Vec<_>>().join("/")
                    }).unwrap_or_else(||location.file.display().to_string());
                    if ui.selectable_label(selected,short).on_hover_text(location.file.display().to_string()).clicked(){
                        chosen=Some(location.file.clone());
                    }
                    ui.label(location.source);
                    let (status,tone) = if location.alias {("Псевдоним",Tone::Neutral)}
                        else if !location.detected() {("Недоступен",Tone::Error)}
                        else if preferred==Some(&location.file) {("Активный",Tone::Good)}
                        else if pin==Some(&location.file) {("Закреплён",Tone::Info)}
                        else {("Найден",Tone::Neutral)};
                    presentation::status(ui,status,tone);
                    ui.end_row();
                }
            });
        });
        if let Some(file)=chosen { self.location=Some(file); }
        if let Some(location)=self.location.as_ref().and_then(|file|tool.locations.iter().find(|l|&l.file==file)).cloned() {
            ui.separator();
            ui.strong("Выбранный файл");
            ui.monospace(location.file.display().to_string());
            ui.small(location.kind.map(|kind|kind.title()).unwrap_or("Тип файла неизвестен"));
            if let Some(result)=self.probes.get(&location.file) {
                ui.collapsing("Вывод проверки версии",|ui|{
                    ui.small(format!("Аргументы: {}",result.arguments.replace('\n'," ")));
                    match &result.result { Ok(text)=>{ui.monospace(text);},Err(error)=>{presentation::status(ui,error,Tone::Error);} }
                });
            }
            self.location_actions(ui,project,index,item,&location,pin);
        }
        ui.collapsing("Проверка версий",|ui|{
            ui.small("Запускаются только явно выбранные доверенные файлы. Аргументы — по одному на строке.");
            if ui.checkbox(&mut self.probe_profile,"Использовать окружение профиля").changed(){self.probes.invalidate();}
            ui.add(egui::TextEdit::multiline(&mut self.args).desired_rows(2).desired_width(f32::INFINITY));
            let jobs:Vec<_>=tool.locations.iter().filter(|l|l.can_probe()).map(|l|(l.file.clone(),self.args.clone())).collect();
            if presentation::action(ui,self.operations_allowed()&&!jobs.is_empty(),"Проверить все файлы",180.0)
                .on_hover_text("Запустить проверку каждого обнаруженного файла. Продолжайте только если доверяете всем файлам.").clicked(){
                let context=self.probe_profile.then(||(project.clone(),index));
                self.probes.start_many(ui.ctx(),jobs,context);
            }
        });
        if let Some(file)=self.probes.pending_file(){ui.horizontal_wrapped(|ui|{ui.spinner();ui.small(format!("Проверяется: {}",file.display()));});}
        ui.collapsing("Зарегистрировать другой файл",|ui|{
            ui.add(egui::TextEdit::singleline(&mut self.manual_file).desired_width(f32::INFINITY).hint_text(r"C:\SDK\bin\tool.exe"));
            if presentation::action(ui,!self.manual_file.trim().is_empty(),"Зарегистрировать",160.0).clicked(){
                self.message=match detection::register(&mut project.profiles[index],&item.command,&self.manual_file){
                    Ok(())=>{self.manual_file.clear();self.refresh_inventory();"Файл добавлен в черновик профиля.".into()},
                    Err(error)=>error,
                };
            }
        });
    }

    fn location_actions(&mut self, ui:&mut egui::Ui,project:&mut Project,index:usize,item:&Item,location:&detection::Location,pin:Option<&PathBuf>){
        let width = 144.0;
        let key = item.key();
        let pinned=pin.is_some_and(|p|detection::same_path(p,&location.file));
        ui.horizontal_wrapped(|ui|{
            if presentation::action(ui,location.can_probe()&&self.operations_allowed(),"Проверить версию",width).clicked(){
                let context=self.probe_profile.then(||(project.clone(),index));
                self.probes.start(ui.ctx(),location.file.clone(),self.args.clone(),context);
            }
            if presentation::action(ui,location.detected(),"Открыть папку",width).clicked(){
                if let Err(error)=detection::open_containing_folder(&location.file){self.message=error;}
            }
            if pinned {
                if presentation::action(ui,true,"Открепить",width).clicked(){
                    project.profiles[index].pins.remove(&key);
                    self.message="Закрепление удалено из черновика.".into();self.refresh_inventory();
                }
            } else if presentation::action(ui,location.direct()&&!std::path::Path::new(&item.command).is_absolute(),"Закрепить",width).clicked(){
                project.profiles[index].pins.insert(key.clone(),location.file.clone());
                self.message="Закреплено в черновике. Примените профиль.".into();self.refresh_inventory();
            }
            if presentation::action(ui,location.detected()&&matches!(location.kind,Some(FileKind::Executable|FileKind::Wrapper)),"В начало PATH",width).clicked(){
                self.message=match detection::prioritize_directory(project,index,&location.file){
                    Ok(())=>"Каталог в начале PATH черновика после venv.".into(),Err(error)=>error,
                };self.refresh_inventory();
            }
            if location.manual&&presentation::action(ui,true,"Убрать регистрацию",width).clicked(){
                detection::forget(&mut project.profiles[index],&item.command,&location.file);
                self.message="Регистрация удалена; файл не изменён.".into();self.refresh_inventory();
            }
        });
    }

    fn path_panel(&mut self,ui:&mut egui::Ui,project:&mut Project,index:usize,item:&Item,tool:&Tool,pin:Option<&PathBuf>){
        ui.strong("Порядок поиска в PATH профиля");
        if tool.path_candidates.is_empty(){ui.small("Нет обнаруженных кандидатов в эффективном PATH.");}
        for (i,file) in tool.path_candidates.iter().enumerate(){
            ui.push_id(i,|ui|{
                let selected=self.location.as_ref()==Some(file);
                if ui.selectable_label(selected,format!("{} · {}",i+1,file.display())).clicked(){self.location=Some(file.clone());}
                if i==0{presentation::status(ui,"Первый кандидат PATH",Tone::Good);}
            });
        }
        if tool.path_candidates.len()>1{presentation::status(ui,"Несколько кандидатов — проверьте приоритет",Tone::Warning);}
        ui.separator();
        ui.strong("Прямой запуск через приложение");
        if let Some(file)=&tool.active{ui.monospace(file.display().to_string());}
        else{ui.small("Активный исполняемый файл отсутствует.");}
        if let Some(pin)=pin{
            ui.small(format!("Закреплено: {}",pin.display()));
            if tool.path_candidate.as_ref().is_some_and(|f|!detection::same_path(f,pin)){
                presentation::status(ui,"PATH и закрепление выбирают разные файлы",Tone::Warning);
            }
            if presentation::action(ui,true,"Открепить",140.0).clicked(){
                project.profiles[index].pins.remove(&item.key());self.refresh_inventory();
            }
        }
        let location=self.location.as_ref().and_then(|file|tool.locations.iter().find(|l|&l.file==file))
            .or_else(||tool.path_candidate.as_ref().and_then(|file|tool.locations.iter().find(|l|&l.file==file))).cloned();
        if let Some(location)=location{ui.separator();ui.small(location.file.display().to_string());self.location_actions(ui,project,index,item,&location,pin);}
        if presentation::action(ui,true,"Редактор PATH",150.0).clicked(){self.management.jump_path=true;}
        ui.small("Закрепление работает при прямом запуске через Dev Workspace; терминал использует PATH. Изменения относятся к черновику профиля и не меняют PATH Windows.");
    }

    fn operations_panel(&mut self,ui:&mut egui::Ui){
        ui.separator();
        let queued=self.management.queue.rows.iter().filter(|r|r.state==OperationState::Waiting).count();
        let running=self.management.queue.busy()||self.packages.busy();
        ui.horizontal(|ui|{
            if ui.button(if self.footer_open{"▼ Операции"}else{"▶ Операции"}).clicked(){self.footer_open=!self.footer_open;}
            if running{ui.spinner();ui.small(format!("В работе · ожидание: {queued}"));}
            else if self.probes.busy(){ui.spinner();ui.small("Проверка версий");}
            else if self.management.queue.log.as_ref().is_some_and(Result::is_err)||self.packages.last_action.as_ref().is_some_and(Result::is_err){
                presentation::status(ui,"Есть сообщение об ошибке",Tone::Error);
            }else if self.management.queue.log.is_some()||self.packages.last_action.is_some(){presentation::status(ui,"Есть результаты операций",Tone::Good);}
            else{ui.small("Нет операций");}
            if !self.management.message.is_empty(){
                ui.add(egui::Label::new(&self.management.message).truncate()).on_hover_text(&self.management.message);
            }
        });
        if !self.footer_open{return;}
        egui::ScrollArea::vertical().id_salt("tool_operation_scroll").auto_shrink([false,false]).show(ui,|ui|{
            if !self.management.message.is_empty(){ui.label(&self.management.message);ui.separator();}
            for row in &self.management.queue.rows{
                let (state,tone)=match row.state{
                    OperationState::Waiting=>("Ожидание",Tone::Neutral),OperationState::Running=>("Выполняется",Tone::Info),
                    OperationState::Done=>("Завершена",Tone::Good),OperationState::Failed=>("Ошибка",Tone::Error),
                    OperationState::Skipped=>("Пропущена",Tone::Neutral)
                };
                ui.horizontal_wrapped(|ui|{
                    presentation::status(ui,state,tone);
                    ui.label(row.label.lines().next().unwrap_or("")).on_hover_text(&row.label);
                });
                ui.separator();
            }
            if let Some(label)=self.packages.job_label(){ui.horizontal_wrapped(|ui|{ui.spinner();ui.label(format!("WinGet: {label}"));});}
            if let Some(file)=self.probes.pending_file(){ui.horizontal_wrapped(|ui|{ui.spinner();ui.label(format!("Проверка версии: {}",file.display()));});}
            for (name,result) in [("Журнал очереди",self.management.queue.log.as_ref()),("WinGet",self.packages.last_action.as_ref())]{
                if let Some(result)=result{
                    let (text,tone)=match result{Ok(t)=>(t,Tone::Good),Err(t)=>(t,Tone::Error)};
                    presentation::status(ui,if tone==Tone::Good{"Завершено"}else{"Ошибка"},tone);
                    ui.collapsing(name,|ui|{ui.monospace(text);});
                }
            }
            if let Some(Err(error))=&self.packages.installed{ui.collapsing("Не удалось получить список WinGet",|ui|{ui.label(error);});}
        });
    }

    fn package_panel(&mut self, ui: &mut egui::Ui, item: &Item) {
        ui.strong("WinGet");
        if !cfg!(windows) {
            ui.label("Установка через WinGet доступна только в Windows.");
            return;
        }
        if item.packages.is_empty() {
            ui.label("Для этого инструмента отдельный пакет WinGet не предусмотрен. Установите его штатным менеджером и зарегистрируйте файл.");
            return;
        }
        if self.package_index >= item.packages.len() { self.package_index = 0; }
        let previous = self.package_index;
        egui::ComboBox::from_id_salt("tool_package")
            .selected_text(item.packages[self.package_index].title)
            .show_ui(ui, |ui| {
                for (index, package) in item.packages.iter().enumerate() {
                    ui.selectable_value(&mut self.package_index, index, package.title);
                }
            });
        if previous != self.package_index {
            self.install_version.clear();
            self.uninstall_version = None;
        }
        let package = item.packages[self.package_index];
        ui.monospace(package.id);
        let checked = self.packages.registered(package.id);
        let checked_known = checked.is_some();
        let registered = checked.filter(|rows| !rows.is_empty()).map(|rows| rows.to_vec());

        if let Some(rows) = &registered {
            for row in rows {
                ui.label(format!("Установленный пакет: {}", row.version.as_deref().unwrap_or("версия не определена")));
                if let Some(version) = &row.available {
                    ui.small(format!("Доступно обновление: {version}"));
                }
            }
        } else if checked_known {
            ui.small("Пакет не найден в списке WinGet.");
        } else {
            ui.small("Статус установки пакета пока неизвестен.");
        }

        ui.small("Запрос списка пакетов или версий вручную принимает соглашение источника winget.");
        let can_manage = !self.packages.busy() && !self.probes.busy() && self.confirm.is_none() && !self.management.queue.busy() && !self.management.confirming();
        if presentation::action(ui, can_manage, "Проверить пакет", 170.0)
            .on_hover_text("Точный запрос пакета из источника winget.")
            .clicked()
        {
            self.packages.check(ui.ctx(), package);
        }
        if let Some(Err(error)) = self.packages.exact.get(package.id) {
            ui.collapsing("Ошибка точной проверки пакета", |ui| { ui.label(error); });
        }
        if presentation::action(ui, can_manage, "Список версий", 170.0)
            .on_hover_text("Запросить версии из источника winget, принимая соглашение источника.")
            .clicked()
        {
            self.packages.versions(ui.ctx(), package);
        }
        if let Some(result) = self.packages.versions.get(package.id) {
            match result {
                Ok(versions) => {
                    let label = if self.install_version.is_empty() {
                        "Последняя доступная".to_owned()
                    } else { self.install_version.clone() };
                    egui::ComboBox::from_id_salt(("available_versions", package.id))
                        .selected_text(label)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.install_version, String::new(), "Последняя доступная");
                            for version in versions {
                                ui.selectable_value(&mut self.install_version, version.clone(), version.as_str());
                            }
                        });
                }
                Err(error) => {
                    ui.collapsing("Не удалось получить версии", |ui| { ui.label(error); });
                }
            }
        }
        ui.add(egui::TextEdit::singleline(&mut self.install_version)
            .desired_width(f32::INFINITY).hint_text("Версия (пусто — последняя)"));
        let version = self.install_version.trim();
        let exact = (!version.is_empty()).then(|| version.to_owned());
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            if presentation::action(ui, can_manage, "Установить", 126.0).clicked() {
                action = Some(Request { package, action: Action::Install, version: exact.clone() });
            }
            if presentation::action(ui, can_manage && registered.is_some(), "Обновить", 126.0).clicked() {
                action = Some(Request { package, action: Action::Upgrade, version: exact.clone() });
            }
        });
        if let Some(rows) = &registered {
            let mut versions: Vec<_> = rows.iter().filter_map(|row| row.version.clone()).collect();
            versions.sort();
            versions.dedup();
            if self.uninstall_version.as_ref().is_some_and(|version| !versions.contains(version)) {
                self.uninstall_version = None;
            }
            egui::ComboBox::from_id_salt(("installed_versions", package.id))
                .selected_text(self.uninstall_version.as_deref().unwrap_or("По умолчанию (самая новая)"))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.uninstall_version, None, "По умолчанию (самая новая)");
                    for version in &versions {
                        ui.selectable_value(&mut self.uninstall_version, Some(version.clone()), version);
                    }
                });
            if presentation::action(ui, can_manage, "Удалить пакет", 126.0).clicked() {
                action = Some(Request { package, action: Action::Uninstall, version: self.uninstall_version.clone() });
            }
        }
        if let Some(request) = action {
            self.confirm = Some(request);
            self.confirm_ack = false;
        }
        ui.small("WinGet изменяет систему, а не черновик. Для некоторых пакетов нужен UAC. Установка конкретной версии не гарантирует параллельное сосуществование.");

        if let Some(Err(error)) = &self.packages.installed {
            ui.collapsing("Ошибка списка WinGet", |ui| { ui.label(error); });
        }

    }

    fn confirmation(&mut self, ctx: &egui::Context) {
        let Some(request) = self.confirm.clone() else { return; };
        let mut accept = false;
        let mut cancel = false;
        egui::Window::new("Подтверждение операции WinGet")
            .collapsible(false).resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_width(370.0);
                ui.strong(request.label());
                ui.monospace(request.package.id);
                match request.action {
                    Action::Install | Action::Upgrade => {
                        ui.label("Установщик может заменить уже установленную версию или установить зависимости. Возможен запрос прав администратора.");
                        ui.checkbox(&mut self.confirm_ack,
                            "Принимаю соглашения выбранного пакета и источника WinGet.");
                    }
                    Action::Uninstall => {
                        ui.label("Пакет может использоваться другими инструментами и проектами. Файлы закреплённых версий могут стать недоступны.");
                        ui.checkbox(&mut self.confirm_ack, "Подтверждаю удаление выбранного пакета.");
                    }
                }
                ui.small("Не закрывайте приложение до завершения операции.");
                ui.horizontal(|ui| {
                    if ui.add_enabled(self.confirm_ack && !self.packages.busy() && !self.probes.busy() && !self.management.queue.busy(),
                        egui::Button::new("Подтвердить")).clicked() { accept = true; }
                    if ui.button("Отмена").clicked() { cancel = true; }
                });
            });
        if accept {
            self.footer_open = true;
            self.packages.execute(ctx, request);
            self.confirm = None;
            self.confirm_ack = false;
        } else if cancel {
            self.confirm = None;
            self.confirm_ack = false;
        }
    }
}
