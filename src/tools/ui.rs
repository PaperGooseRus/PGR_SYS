//! Интерфейс каталога инструментов. Системные операции отделены от черновика профиля.
use crate::{
    background::Background,
    path::{layout::child, scanner::FileKind, tool_key},
    tools::{catalog::{self, Item}, detection::{self, Input, Inventory, Tool},
        packages::{Action, Manager, Request}, versions::Probes, management::{Management, Section}},
    workspace::Project,
};
use eframe::egui;
use std::path::PathBuf;

pub(crate) struct Page {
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
        if self.management.queue.poll() {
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

    fn refresh_inventory(&mut self) {
        self.inventory = None;
        self.refresh = true;
    }

    fn set_selection(&mut self, item: &Item) {
        self.management.reset_selection();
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
            self.input = Some(input);
            self.refresh_inventory();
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

    pub fn show(&mut self, ui: &mut egui::Ui, project: &mut Project, index: usize) {
        self.poll(ui.ctx());
        ui.heading("Инструменты разработки");
        self.management.nav(ui);
        self.update_inventory(ui, project, index);
        self.management.status(ui);
        let blocked = self.packages.busy() || self.probes.busy() || self.confirm.is_some();
        self.management.confirmation(ui.ctx(), blocked);
        if matches!(self.management.section, Section::Bundles | Section::Profile) {
            let inventory = self.inventory.as_ref().and_then(|r| r.as_ref().ok());
            egui::ScrollArea::vertical().id_salt("tool_management_pages").show(ui, |ui| {
                match self.management.section {
                    Section::Bundles => self.management.bundles(ui, project, index, inventory, &self.packages, blocked),
                    Section::Profile => self.management.profile(ui, project, index, inventory, &self.packages, &mut self.probes, blocked),
                    _ => {}
                }
            });
            if let Some(name) = self.management.jump.take() {
                self.management.section = Section::Catalog;
                self.category = "Все направления";
                self.search.clear();
                if let Some(item) = Self::items(project,index).into_iter().find(|i|i.key()==name) { self.set_selection(&item); }
            }
            self.confirmation(ui.ctx());
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.search)
                .desired_width(170.0).hint_text("Поиск инструментов"));
            let items = Self::items(project, index);
            let mut categories = vec!["Все направления"];
            for item in &items {
                if !categories.contains(&item.category) {
                    categories.push(item.category);
                }
            }
            if !categories.contains(&self.category) {
                self.category = "Все направления";
            }
            egui::ComboBox::from_id_salt("tool_category")
                .selected_text(self.category)
                .show_ui(ui, |ui| {
                    for category in categories {
                        ui.selectable_value(&mut self.category, category, category);
                    }
                });
            if ui.add_enabled(self.scan.is_none() && !self.probes.busy(), egui::Button::new("Перепроверить файлы")).clicked() {
                self.refresh_inventory();
                self.probes.invalidate();
            }
            #[cfg(windows)]
            if ui.add_enabled(!self.packages.busy() && !self.management.queue.busy() && !self.management.confirming(), egui::Button::new("Обновить WinGet"))
                .on_hover_text("Запросить список пакетов, принимая соглашение источника winget.")
                .clicked()
            {
                self.packages.list(ui.ctx(), true);
                self.packages_started = true;
            }
        });

        ui.collapsing("Свои инструменты профиля", |ui| {
            ui.small("Дополнительные имена команд — по одному на строке. Список сохранится при применении профиля.");
            ui.add(egui::TextEdit::multiline(&mut project.profiles[index].tools)
                .desired_rows(3).desired_width(f32::INFINITY));
        });
        self.update_inventory(ui, project, index);

        if let Some(result) = &self.packages.last_action {
            let (title, text) = match result {
                Ok(text) => ("WinGet: последняя операция завершена", text),
                Err(text) => ("WinGet: ошибка последней операции", text),
            };
            ui.collapsing(title, |ui| {
                egui::ScrollArea::vertical().id_salt("package_log")
                    .max_height(130.0).show(ui, |ui| { ui.label(text); });
            });
        }
        if let Some(label) = self.packages.job_label() {
            ui.horizontal_wrapped(|ui| {
                ui.spinner();
                ui.small(format!("WinGet: {label}"));
            });
        } else if let Some(result) = self.packages.installed.as_ref() {
            match result {
                Ok(_) => { ui.small("Список пакетов WinGet получен."); }
                Err(error) => {
                    ui.small("Список пакетов WinGet недоступен.").on_hover_text(error);
                }
            }
        }

        let items = Self::items(project, index);
        let filter = self.search.trim().to_lowercase();
        let visible: Vec<_> = items.iter().filter(|item| {
            (self.management.section != Section::Installed || self.found_tool(item).is_some_and(Tool::found) || item.packages.iter().any(|p|self.packages.registered(p.id).is_some_and(|r|!r.is_empty())))
                && (self.category == "Все направления" || self.category == item.category)
                && (filter.is_empty()
                    || item.name.to_lowercase().contains(&filter)
                    || item.command.to_lowercase().contains(&filter)
                    || item.description.to_lowercase().contains(&filter)
                    || item.packages.iter().any(|package| package.id.to_lowercase().contains(&filter)))
        }).collect();

        if !visible.iter().any(|item| item.key() == self.selected) {
            if let Some(item) = visible.first() {
                self.set_selection(item);
            }
        }

        let size = ui.available_size().max(egui::Vec2::ZERO);
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let gap = ui.spacing().item_spacing.x;
        let left_width = ((rect.width() - gap).max(0.0) * 0.36).min(310.0);
        let middle = rect.left() + left_width;
        let left_rect = egui::Rect::from_min_max(rect.min, egui::pos2(middle, rect.bottom()));
        let right_rect = egui::Rect::from_min_max(
            egui::pos2((middle + gap).min(rect.right()), rect.top()), rect.max);
        let mut left = child(ui, "tool_catalog", left_rect);
        let mut right = child(ui, "tool_detail", right_rect);

        let mut next = None;
        egui::ScrollArea::vertical().id_salt("catalog_items").auto_shrink([false, false])
            .show(&mut left, |ui| {
                if visible.is_empty() {
                    ui.label("Ничего не найдено.");
                }
                let mut category = "";
                for item in &visible {
                    if category != item.category {
                        category = item.category;
                        ui.separator();
                        ui.strong(category);
                    }
                    let key = item.key();
                    let status = self.status(item);
                    let locations = self.found_tool(item).map(|t|t.locations.iter().filter(|l|l.detected()).count()).unwrap_or(0);
                    let update = item.packages.iter().any(|p|self.packages.registered(p.id).is_some_and(|r|r.iter().any(|r|r.available.is_some())));
                    let status = format!("{status} · {locations} файлов{}", if update {" · обновление"} else {""});
                    if ui.selectable_label(self.selected == key, format!("{}\n{status}", item.name))
                        .on_hover_text(item.description).clicked() {
                        next = Some((**item).clone());
                    }
                }
            });
        if let Some(item) = next {
            if self.selected != item.key() { self.set_selection(&item); }
        }

        if let Some(item) = visible.iter().find(|item| item.key() == self.selected) {
            egui::ScrollArea::vertical().id_salt(("tool_details", item.key()))
                .auto_shrink([false, false]).show(&mut right, |ui| {
                    self.details(ui, project, index, item);
                });
        }

        self.confirmation(ui.ctx());
    }

    fn details(&mut self, ui: &mut egui::Ui, project: &mut Project, index: usize, item: &Item) {
        ui.heading(&item.name);
        ui.label(format!("{} · {}", item.command, item.description));
        ui.strong(self.status(item));
        if !item.note.is_empty() { ui.small(item.note); }

        if let Some(Ok(inventory)) = &self.inventory {
            if let Some(error) = &inventory.profile_error {
                ui.small(error);
            }
        }
        if let Some(Err(error)) = &self.inventory {
            ui.label(error);
        }
        let tool = self.found_tool(item).cloned().unwrap_or_default();
        let key = tool_key(&item.command);
        let pin = project.profiles[index].pins.get(&key).cloned();

        ui.separator();
        ui.strong("Установленные файлы и версии");
        if self.scan.is_some() {
            ui.small("Обнаружение файлов в фоне…");
        }
        if let Some(file) = &tool.active {
            ui.label(format!("Активный при прямом запуске: {}", file.display()));
        }
        if let Some(file) = &tool.path_candidate {
            ui.small(format!("Первый кандидат PATH: {}", file.display()));
        }
        if let Some(required) = project.profiles[index].requirements.get(&key) {
            let (status, _) = crate::tools::diagnostics::requirement_status(&key, Some(&tool), required, &self.probes);
            ui.label(format!("Требование профиля: {required} · {status}"));
        }
        if crate::tools::passport::valid_tool(&key) && ui.button("Добавить в требования профиля").clicked() {
            project.profiles[index].requirements.entry(key.clone()).or_insert("*".into());
        }
        if let Some(error) = &tool.pin_error { ui.label(error); }
        if let Some(file) = &pin {
            ui.label(format!("Закреплено в черновике: {}", file.display()));
            if ui.button("Открепить").clicked() {
                project.profiles[index].pins.remove(&key);
                self.refresh_inventory();
            }
        }
        ui.small("Проверка версии запускает только явно выбранный доверенный файл. Аргументы — по одному на строке.");
        if ui.checkbox(&mut self.probe_profile, "Использовать окружение профиля (если задан корень проекта)").changed() {
            self.probes.invalidate();
        }
        ui.add(egui::TextEdit::multiline(&mut self.args)
            .desired_rows(2).desired_width(f32::INFINITY));

        enum Change {
            Pin(PathBuf),
            Forget(PathBuf),
            Prioritize(PathBuf),
        }
        let mut change = None;
        if tool.locations.is_empty() && self.scan.is_none() {
            ui.label("Файлы не найдены. Проверьте пакеты ниже или укажите расположение вручную.");
        }
        for location in &tool.locations {
            ui.push_id(&location.file, |ui| {
                ui.group(|ui| {
                    ui.monospace(location.file.display().to_string());
                    let mut status = location.source.to_owned();
                    if let Some(kind) = location.kind {
                        status.push_str(" · ");
                        status.push_str(kind.title());
                    } else {
                        status.push_str(" · Файл недоступен");
                    }
                    if location.alias {
                        status.push_str(" · Псевдоним WindowsApps, установка не подтверждена");
                    }
                    if pin.as_ref().is_some_and(|file| detection::same_path(file, &location.file)) {
                        status.push_str(" · Закреплён");
                    }
                    ui.small(status);

                    if self.probes.pending_file() == Some(location.file.as_path()) {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.small("Проверяется версия…");
                        });
                    }
                    if let Some(result) = self.probes.results.get(&location.file) {
                        ui.small(format!("Проверено с аргументами: {}", result.arguments.replace('\n', " ")));
                        match &result.result {
                            Ok(text) => { ui.label(text); }
                            Err(text) => { ui.label(format!("Ошибка проверки: {text}")); }
                        }
                    }

                    ui.horizontal_wrapped(|ui| {
                        if ui.add_enabled(
                            location.can_probe() && !self.probes.busy() && !self.packages.busy() && !self.management.queue.busy() && !self.management.confirming() && self.confirm.is_none(),
                            egui::Button::new("Версия"),
                        ).clicked() {
                            let context = self.probe_profile.then(|| (project.clone(), index));
                            self.probes.start(ui.ctx(), location.file.clone(), self.args.clone(), context);
                        }
                        if location.file.is_file() && ui.button("Открыть папку").clicked() {
                            if let Err(error) = detection::open_containing_folder(&location.file) { self.message = error; }
                        }
                        let is_pinned = pin.as_ref().is_some_and(|file| detection::same_path(file, &location.file));
                        if ui.add_enabled(location.direct() && !is_pinned && !std::path::Path::new(&item.command).is_absolute(),
                            egui::Button::new("Закрепить"))
                            .on_hover_text("Использовать этот файл при прямом запуске команды из профиля.")
                            .clicked()
                        {
                            change = Some(Change::Pin(location.file.clone()));
                        }
                        if ui.add_enabled(location.detected()
                            && matches!(location.kind, Some(FileKind::Executable | FileKind::Wrapper)),
                            egui::Button::new("В начало PATH профиля"))
                            .on_hover_text("Добавить или переместить каталог в начало списка профиля после Python venv.")
                            .clicked()
                        {
                            change = Some(Change::Prioritize(location.file.clone()));
                        }
                        if location.manual && ui.button("Убрать из регистрации").clicked() {
                            change = Some(Change::Forget(location.file.clone()));
                        }
                    });
                });
            });
        }

        if let Some(change) = change {
            self.message = match change {
                Change::Pin(file) => {
                    project.profiles[index].pins.insert(key.clone(), file);
                    "Версия закреплена в черновике. Примените профиль.".into()
                }
                Change::Forget(file) => {
                    detection::forget(&mut project.profiles[index], &item.command, &file);
                    "Ручная регистрация удалена. Файл на диске не изменён.".into()
                }
                Change::Prioritize(file) => {
                    match detection::prioritize_directory(project, index, &file) {
                        Ok(()) => "Каталог перемещён в начало PATH черновика.".into(),
                        Err(error) => error,
                    }
                }
            };
            self.refresh_inventory();
        }

        ui.collapsing("Добавить другую установленную версию", |ui| {
            ui.small("Укажите полный путь к исполняемому файлу. Регистрация не меняет PATH Windows.");
            ui.add(egui::TextEdit::singleline(&mut self.manual_file)
                .desired_width(f32::INFINITY).hint_text(r"C:\SDK\bin\tool.exe"));
            if ui.add_enabled(!self.manual_file.trim().is_empty(), egui::Button::new("Зарегистрировать файл")).clicked() {
                self.message = match detection::register(&mut project.profiles[index], &item.command, &self.manual_file) {
                    Ok(()) => {
                        self.manual_file.clear();
                        self.refresh_inventory();
                        "Файл зарегистрирован в профиле. Нажмите «Применить профиль».".into()
                    }
                    Err(error) => error,
                };
            }
        });
        if !self.message.is_empty() { ui.label(&self.message); }
        ui.small("Закрепление действует для прямого запуска Dev Workspace; для терминала добавьте каталог в PATH профиля. CMD/BAT нельзя закреплять.");

        ui.separator();
        self.package_panel(ui, item);
        let inventory = self.inventory.as_ref().and_then(|r|r.as_ref().ok());
        let blocked = self.packages.busy() || self.probes.busy() || self.confirm.is_some();
        self.management.provider_panel(ui, project, index, item, inventory, blocked);
    }

    fn package_panel(&mut self, ui: &mut egui::Ui, item: &Item) {
        ui.strong("Управление пакетами");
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
        if ui.add_enabled(can_manage, egui::Button::new("Проверить выбранный пакет"))
            .on_hover_text("Точный запрос пакета из источника winget.")
            .clicked()
        {
            self.packages.check(ui.ctx(), package);
        }
        if let Some(Err(error)) = self.packages.exact.get(package.id) {
            ui.collapsing("Ошибка точной проверки пакета", |ui| { ui.label(error); });
        }
        if ui.add_enabled(can_manage, egui::Button::new("Получить список версий"))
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
            if ui.add_enabled(can_manage, egui::Button::new("Установить")).clicked() {
                action = Some(Request { package, action: Action::Install, version: exact.clone() });
            }
            if ui.add_enabled(can_manage && registered.is_some(), egui::Button::new("Обновить")).clicked() {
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
            if ui.add_enabled(can_manage, egui::Button::new("Удалить пакет")).clicked() {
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
            self.packages.execute(ctx, request);
            self.confirm = None;
            self.confirm_ack = false;
        } else if cancel {
            self.confirm = None;
            self.confirm_ack = false;
        }
    }
}
