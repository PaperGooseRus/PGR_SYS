//! Интерфейс комплектов, паспорта и дополнительных поставщиков.
use crate::{
    path::tool_key,
    tools::{catalog::{self,Item}, detection::Inventory, diagnostics, packages,
        passport::{self,Bundle,Passport,Requirements}, providers::{self,Action,Operation,Request}, versions::Probes},
    workspace::Project,
};
use eframe::egui;
use std::{path::{Path,PathBuf},collections::BTreeSet};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Section { #[default] Catalog, Installed, Bundles, Profile }

#[derive(Default)]
pub(crate) struct Management {
    pub section: Section,
    pub queue: providers::Queue,
    confirmation: Vec<Operation>,
    ack: bool,
    pub message: String,
    provider_index: usize,
    provider_version: String,
    bundle_name: String,
    bundle_text: String,
    bundles: Vec<Bundle>,
    dirty: bool,
    selected_bundle: usize,
    transport: String,
    overwrite: bool,
    export_env: bool,
    import_env: bool,
    imported: Option<Passport>,
    requirement_name: String,
    requirement_version: String,
    pub jump: Option<String>,
}

impl Management {
    pub fn new(storage:Option<&dyn eframe::Storage>)->Self{
        Self {bundles:storage.and_then(|s|eframe::get_value(s,"tool_bundles_v1")).unwrap_or_default(),..Default::default()}
    }
    pub fn save(&mut self, frame: &mut eframe::Frame) {
        if self.dirty {
            if let Some(storage) = frame.storage_mut() {
                eframe::set_value(storage, "tool_bundles_v1", &self.bundles);
                storage.flush();
                self.dirty = false;
            }
        }
    }
    pub fn reset_selection(&mut self){self.provider_index=0; self.provider_version.clear();}
    pub fn confirming(&self)->bool{!self.confirmation.is_empty()}
    pub fn nav(&mut self,ui:&mut egui::Ui){
        ui.horizontal_wrapped(|ui|{
            for (section,label) in [(Section::Catalog,"Каталог"),(Section::Installed,"Установленные"),
                (Section::Bundles,"Комплекты"),(Section::Profile,"Профиль проекта")]{
                ui.selectable_value(&mut self.section,section,label);
            }
        });
    }
    pub fn status(&self,ui:&mut egui::Ui){
        if self.queue.busy(){ui.horizontal(|ui|{ui.spinner();ui.label("Выполняется операция менеджера пакетов…");});}
        if let Some(result)=&self.queue.log{
            let (title,log)=match result{Ok(t)=>("Журнал: операция завершена",t),Err(e)=>("Журнал: операция завершилась ошибкой",e)};
            ui.collapsing(title,|ui|{egui::ScrollArea::vertical().id_salt("provider_log").max_height(180.0).show(ui,|ui|{ui.monospace(log);});});
        }
        if !self.message.is_empty(){ui.label(&self.message);}
    }

    fn confirm(&mut self,operations:Vec<Operation>){
        if !operations.is_empty(){self.confirmation=operations;self.ack=false;}
    }
    pub fn confirmation(&mut self,ctx:&egui::Context,blocked:bool){
        if !self.confirming(){return;}
        let mut accept=false;let mut cancel=false;
        egui::Window::new("Подтверждение действий с пакетами").collapsible(false)
            .default_width(550.0).anchor(egui::Align2::CENTER_CENTER,egui::Vec2::ZERO)
            .show(ctx,|ui|{
                ui.label("Действия выполняются на компьютере, а не в черновике. Установщики могут запускать скрипты, требовать UAC, изменять PATH и заменять версии.");
                egui::ScrollArea::vertical().max_height(220.0).show(ui,|ui|{
                    for op in &self.confirmation{ui.monospace(op.label());ui.separator();}
                });
                ui.small("Pacman -Syu обновляет всё окружение MSYS2. При ошибке очередь останавливается без отката. Не закрывайте приложение.");
                ui.checkbox(&mut self.ack,"Доверяю менеджерам, источникам и проектным манифестам; принимаю соглашения пакетов и подтверждаю действия.");
                ui.horizontal(|ui|{
                    if ui.add_enabled(self.ack&&!blocked&&!self.queue.busy(),egui::Button::new("Выполнить")).clicked(){accept=true;}
                    if ui.button("Отмена").clicked(){cancel=true;}
                });
            });
        if accept{let ops=std::mem::take(&mut self.confirmation);self.queue.start(ctx,ops);}
        if cancel{self.confirmation.clear();}
    }

    pub fn provider_panel(&mut self,ui:&mut egui::Ui,project:&mut Project,index:usize,item:&Item,inventory:Option<&Inventory>,blocked:bool){
        let recipes=providers::recipes(&item.key());
        if recipes.is_empty(){return;}
        ui.separator();ui.strong("Другие менеджеры пакетов");
        self.provider_index=self.provider_index.min(recipes.len()-1);
        let previous=self.provider_index;
        egui::ComboBox::from_id_salt("provider_select").selected_text(recipes[self.provider_index].provider.name())
            .show_ui(ui,|ui|{for (i,recipe) in recipes.iter().enumerate(){ui.selectable_value(&mut self.provider_index,i,recipe.provider.name());}});
        if previous!=self.provider_index{self.provider_version.clear();}
        let recipe=recipes[self.provider_index];
        let provider=recipe.provider;
        let manager=provider.executable();
        ui.monospace(recipe.target);
        if provider.project_only(){ui.small("Устанавливаются зависимости из манифеста в корне проекта, а не сам менеджер.");}
        if provider==providers::Provider::Scoop{ui.small("Используются только уже установленные Scoop и его настроенные buckets. Доступность версии зависит от bucket.");}
        if provider==providers::Provider::Pacman{ui.small("Для UCRT64; обновление затрагивает все пакеты MSYS2.");}
        if provider==providers::Provider::Component{ui.small("Компоненты добавляются в stable toolchain.");}
        let profile=&mut project.profiles[index];
        let mut file=profile.manager_paths.get(manager).map(|p|p.to_string_lossy().into_owned()).unwrap_or_default();
        if ui.add(egui::TextEdit::singleline(&mut file).desired_width(f32::INFINITY)
            .hint_text(format!("Абсолютный путь к {manager}"))).changed(){
            if file.trim().is_empty(){profile.manager_paths.remove(manager);}
            else{profile.manager_paths.insert(manager.into(),PathBuf::from(file.trim()));}
        }
        let mut candidates:Vec<PathBuf>=inventory.and_then(|i|i.tools.get(&tool_key(manager)))
            .map(|t|t.locations.iter().filter(|l|providers::manager_valid(provider,&l.file)).map(|l|l.file.clone()).collect()).unwrap_or_default();
        // Scoop может быть PowerShell-скриптом, который не является обычным PATH executable.
        if provider==providers::Provider::Scoop{
            if let Some(home)=std::env::var_os("USERPROFILE"){
                let p=PathBuf::from(home).join("scoop/apps/scoop/current/bin/scoop.ps1");
                if providers::manager_valid(provider,&p)&&!candidates.contains(&p){candidates.push(p);}
            }
            if let Some(root)=std::env::var_os("SCOOP"){
                let p=PathBuf::from(root).join("apps/scoop/current/bin/scoop.ps1");
                if providers::manager_valid(provider,&p)&&!candidates.contains(&p){candidates.push(p);}
            }
        }
        egui::ComboBox::from_id_salt(("manager_candidates",manager)).selected_text("Выбрать обнаруженный менеджер")
            .show_ui(ui,|ui|{for candidate in candidates{if ui.button(candidate.display().to_string()).clicked(){profile.manager_paths.insert(manager.into(),candidate);}}});
        let valid=profile.manager_paths.get(manager).is_some_and(|p|providers::manager_valid(provider,p));
        ui.small(if valid{"Менеджер найден. Проверьте доверенность файла перед запуском."}else{"Менеджер не настроен или файл недоступен."});
        if provider.exact(){
            ui.add(egui::TextEdit::singleline(&mut self.provider_version).hint_text("Версия / канал (необязательно)").desired_width(f32::INFINITY));
        }
        let mut selected=None;
        ui.horizontal_wrapped(|ui|{
            for action in [Action::Inspect,Action::Available,Action::Install,Action::Upgrade,Action::Remove]{
                let supported=match (provider,action){
                    (providers::Provider::Component,Action::Upgrade)|(providers::Provider::UvPython,Action::Upgrade)
                    |(providers::Provider::Uv,Action::Available)=>false,
                    (providers::Provider::Vcpkg|providers::Provider::Conan,Action::Upgrade|Action::Remove)=>false,
                    _=>true
                };
                if ui.add_enabled(valid&&supported&&!blocked&&!self.queue.busy()&&!self.confirming(),egui::Button::new(action.title())).clicked(){selected=Some(action);}
            }
        });
        if let Some(action)=selected {
            let version=if matches!(action,Action::Inspect|Action::Available){""}else{self.provider_version.as_str()};
            match Request::new(recipe,action,version,project,&project.profiles[index]){
                Ok(request)=>self.confirm(vec![Operation::Other(request)]),
                Err(e)=>self.message=e,
            }
        }
    }

    fn plan(&mut self,requirements:&Requirements,project:&Project,index:usize,inventory:Option<&Inventory>,manager:&packages::Manager){
        let Some(inventory)=inventory else {self.message="Сначала дождитесь обнаружения инструментов.".into();return;};
        let mut operations=Vec::new();let mut skipped=Vec::new();let mut keys=BTreeSet::new();
        let profile=&project.profiles[index];
        let items=catalog::items(&profile.tools);
        for (name,version) in requirements{
            if inventory.tools.get(name).is_some_and(|t|t.found()) {
                if version!="*"{skipped.push(format!("{name}: найден; точную версию проверьте вручную."));}
                else if inventory.tools.get(name).is_some_and(|t|t.active.is_none()&&t.path_candidate.is_none()){skipped.push(format!("{name}: найден вне активного PATH; настройте профиль."));}
                continue;
            }
            let item=items.iter().find(|i|i.key()==*name);
            let mut operation=None;
            for recipe in providers::recipes(name) {
                // Рецепты зависимостей не устанавливают сам CLI.
                if recipe.provider.project_only() || (version!="*"&&!matches!(recipe.provider,providers::Provider::Rustup|providers::Provider::UvPython|providers::Provider::Uv|providers::Provider::Npm)){continue;}
                if version!="*"&&name=="cargo"{continue;}
                if let Ok(request)=Request::new(recipe,Action::Install,if version=="*" {""}else{version},project,profile){
                    operation=Some(Operation::Other(request));break;
                }
            }
            // Пакеты WinGet часто содержат несколько CLI и их версии не равны версии команды.
            if operation.is_none()&&version=="*"&&cfg!(windows) {
                if item.is_some_and(|i|i.packages.iter().any(|p|manager.registered(p.id).is_some_and(|r|!r.is_empty()))) {
                    skipped.push(format!("{name}: пакет уже установлен; настройте PATH или компоненты."));continue;
                }
                if let Some(package)=item.and_then(|i|i.packages.first()).copied(){
                    operation=Some(Operation::Winget(packages::Request{package,action:packages::Action::Install,version:None}));
                }
            }
            match operation {
                Some(op) if keys.insert(op.key())=>operations.push(op),
                Some(_)=>{},
                None=>skipped.push(format!("{name}: настройте менеджер или выберите версию в каталоге.")),
            }
        }
        self.message=format!("Операций к выполнению: {}. {}\n{}",operations.len(),
            if skipped.is_empty(){"Остальные инструменты найдены."}else{"Требуется ручная проверка:"},skipped.join("\n"));
        self.confirm(operations);
    }

    fn file_controls(&mut self,ui:&mut egui::Ui){
        ui.add(egui::TextEdit::singleline(&mut self.transport).desired_width(f32::INFINITY).hint_text("Абсолютный путь к .toml"));
        ui.checkbox(&mut self.overwrite,"Разрешить перезапись существующего файла");
    }
    fn write(&mut self,passport:Passport){
        self.message=match passport.write(Path::new(self.transport.trim()),self.overwrite){
            Ok(())=>"Файл сохранён.".into(),Err(e)=>e};
        self.overwrite=false;
    }
    fn read(&mut self,bundle:bool){
        self.imported=None;
        match Passport::read(Path::new(self.transport.trim())){
            Ok(p) if p.bundle==bundle=>{self.message=format!("Прочитан паспорт «{}». Проверьте содержимое перед применением.",p.name);self.imported=Some(p);}
            Ok(_)=>self.message="Этот файл относится к другому типу паспорта.".into(),Err(e)=>self.message=e
        }
    }

    pub fn bundles(&mut self,ui:&mut egui::Ui,project:&mut Project,index:usize,inventory:Option<&Inventory>,manager:&packages::Manager,blocked:bool){
        let mut bundles=passport::builtins();
        let builtin_count=bundles.len();
        bundles.extend(self.bundles.clone());
        self.selected_bundle=self.selected_bundle.min(bundles.len()-1);
        ui.heading("Комплекты инструментов");
        ui.horizontal_wrapped(|ui|{
            for (i,bundle) in bundles.iter().enumerate(){ui.selectable_value(&mut self.selected_bundle,i,&bundle.name);}
        });
        let bundle=bundles[self.selected_bundle].clone();
        for (name,version) in &bundle.requirements {
            let found=inventory.and_then(|i|i.tools.get(name)).is_some_and(|t|t.found());
            ui.label(format!("{} · {} · {}",name,version,if found{"Найден"}else if inventory.is_none(){"Не проверен"}else{"Не найден"}));
        }
        ui.horizontal_wrapped(|ui|{
            if ui.button("Добавить требования в профиль").clicked(){
                for (k,v) in &bundle.requirements {project.profiles[index].requirements.entry(k.clone()).or_insert_with(||v.clone());}
                self.message="Требования добавлены; существующие версии сохранены. Примените профиль.".into();
            }
            if ui.add_enabled(!blocked&&!self.queue.busy()&&!self.confirming(),egui::Button::new("Установить недостающие")).clicked(){
                self.plan(&bundle.requirements,project,index,inventory,manager);
            }
        });
        ui.separator();ui.strong("Свой комплект");
        if ui.button("Загрузить выбранный комплект в редактор").clicked(){
            self.bundle_name=bundle.name.clone();
            self.bundle_text=bundle.requirements.iter().map(|(k,v)|format!("{k}={v}")).collect::<Vec<_>>().join("\n");
        }
        ui.text_edit_singleline(&mut self.bundle_name);
        ui.add(egui::TextEdit::multiline(&mut self.bundle_text).desired_rows(5).desired_width(f32::INFINITY).hint_text("gcc=15.2.0\ncmake=*"));
        if ui.button("Взять требования профиля").clicked(){
            self.bundle_text=project.profiles[index].requirements.iter().map(|(k,v)|format!("{k}={v}")).collect::<Vec<_>>().join("\n");
        }
        if ui.button("Сохранить новый комплект").clicked(){
            match passport::parse_requirements(&self.bundle_text){
                Ok(requirements) if !requirements.is_empty()&&!self.bundle_name.trim().is_empty()=>{
                    self.bundles.push(Bundle{name:self.bundle_name.trim().into(),requirements});self.dirty=true;
                    self.selected_bundle=builtin_count+self.bundles.len()-1;self.message="Комплект сохранён.".into();
                }
                Ok(_)=>self.message="Заполните имя и требования.".into(),Err(e)=>self.message=e
            }
        }
        if self.selected_bundle>=builtin_count&&self.selected_bundle-builtin_count<self.bundles.len()
            && ui.button("Сохранить изменения выбранного комплекта").clicked(){
            match passport::parse_requirements(&self.bundle_text){
                Ok(requirements) if !requirements.is_empty()&&!self.bundle_name.trim().is_empty()=>{
                    self.bundles[self.selected_bundle-builtin_count]=Bundle{name:self.bundle_name.trim().into(),requirements};
                    self.dirty=true;self.message="Комплект изменён.".into();
                }
                Ok(_)=>self.message="Заполните имя и требования.".into(),Err(e)=>self.message=e
            }
        }
        if self.selected_bundle>=builtin_count&&self.selected_bundle-builtin_count<self.bundles.len()
            && ui.button("Удалить выбранный свой комплект").clicked(){
            self.bundles.remove(self.selected_bundle-builtin_count);self.selected_bundle=0;self.dirty=true;
        }
        ui.separator();ui.strong("Обмен комплектами");
        self.file_controls(ui);
        ui.horizontal_wrapped(|ui|{
            if ui.button("Экспорт комплекта").clicked(){self.write(Passport{name:bundle.name,bundle:true,requirements:bundle.requirements,..Default::default()});}
            if ui.button("Прочитать комплект").clicked(){self.read(true);}
        });
        if let Some(p)=self.imported.as_ref().filter(|p|p.bundle){
            ui.label(format!("{}: {} требований",p.name,p.requirements.len()));
            for(k,v)in &p.requirements{ui.monospace(format!("{k}={v}"));}
            if ui.button("Добавить импортированный комплект").clicked(){
                let p=self.imported.take().unwrap();self.bundles.push(Bundle{name:p.name,requirements:p.requirements});self.dirty=true;
                self.selected_bundle=builtin_count+self.bundles.len()-1;
            }
        }
    }

    pub fn profile(&mut self,ui:&mut egui::Ui,project:&mut Project,index:usize,inventory:Option<&Inventory>,manager:&packages::Manager,probes:&mut Probes,blocked:bool){
        ui.heading("Требования и диагностика профиля");
        ui.small("Версия * означает любую. Закрепление файла и требование к версии — разные настройки. Изменения сохраняются через «Применить профиль».");
        ui.horizontal_wrapped(|ui|{
            ui.add(egui::TextEdit::singleline(&mut self.requirement_name).hint_text("Команда").desired_width(120.0));
            ui.add(egui::TextEdit::singleline(&mut self.requirement_version).hint_text("Версия или *").desired_width(110.0));
            if ui.button("Добавить / изменить").clicked(){
                match passport::requirement(&self.requirement_name,if self.requirement_version.trim().is_empty(){"*"}else{&self.requirement_version}){
                    Ok((k,v))=>{project.profiles[index].requirements.insert(k,v);self.requirement_name.clear();self.requirement_version.clear();},
                    Err(e)=>self.message=e
                }
            }
        });
        let requirements=project.profiles[index].requirements.clone();
        let mut remove=None;
        let mut probe_jobs=Vec::new();
        let items=catalog::items(&project.profiles[index].tools);
        for(name,version)in &requirements{
            let tool=inventory.and_then(|i|i.tools.get(name));
            let(status,ok)=diagnostics::requirement_status(name,tool,version,probes);
            ui.push_id(name,|ui|{
                ui.horizontal_wrapped(|ui|{
                    ui.strong(format!("{name} {version}"));
                    ui.label(if ok{egui::RichText::new(status).color(egui::Color32::from_rgb(80,165,100))}else{egui::RichText::new(status)});
                    if ui.button("Карточка").clicked(){self.jump=Some(name.clone());}
                    if ui.button("Удалить требование").clicked(){remove=Some(name.clone());}
                });
                if let Some(file)=tool.and_then(|t|t.active.as_ref().or(t.path_candidate.as_ref())){
                    ui.small(file.display().to_string());
                    if tool.is_some_and(|t|t.locations.iter().any(|l|l.can_probe()&&crate::tools::detection::same_path(&l.file,file))){
                        let args=items.iter().find(|i|i.key()==*name).map(|i|i.args.clone()).unwrap_or("--version".into());
                        if version!="*"{probe_jobs.push((file.clone(),args.clone()));}
                        if ui.add_enabled(!blocked&&!self.queue.busy()&&!self.confirming()&&!probes.busy(),egui::Button::new("Проверить версию")).clicked(){
                            probes.start(ui.ctx(),file.clone(),args,Some((project.clone(),index)));
                        }
                    }
                }
                for dep in diagnostics::dependencies(name){
                    if !inventory.and_then(|i|i.tools.get(*dep)).is_some_and(|t|t.active.is_some()||t.path_candidate.is_some()){
                        ui.small(format!("Возможная зависимость недоступна: {dep}"));
                    }
                }
            });
        }
        if let Some(name)=remove{project.profiles[index].requirements.remove(&name);}
        if ui.add_enabled(!blocked&&!self.queue.busy()&&!self.confirming()&&!probes.busy()&&!probe_jobs.is_empty(),egui::Button::new("Проверить версии требований (доверенные файлы)")).clicked(){
            probes.start_many(ui.ctx(),probe_jobs,Some((project.clone(),index)));
        }
        if ui.add_enabled(!blocked&&!self.queue.busy()&&!self.confirming(),egui::Button::new("Установить недостающие инструменты")).clicked(){
            self.plan(&requirements,project,index,inventory,manager);
        }
        ui.separator();ui.strong("Диагностика");
        if let Some(inventory)=inventory{
            if let Some(error)=&inventory.profile_error{ui.label(error);}
            for issue in &inventory.issues{ui.label(issue);}
            if inventory.issues.is_empty()&&inventory.profile_error.is_none(){ui.small("Проблемы PATH и закреплений не обнаружены.");}
        }else{ui.small("Ожидается проверка файлов.");}
        for item in &items{
            for package in item.packages{
                if let Some(rows)=manager.registered(package.id){
                    for row in rows.iter().filter(|r|r.available.is_some()){
                        ui.small(format!("Обновление WinGet: {} → {}",package.title,row.available.as_deref().unwrap_or("")));
                    }
                }
            }
        }
        ui.separator();ui.strong("Переносимый паспорт проекта");
        ui.small("TOML содержит требования; локальные PATH, закрепления, пути менеджеров и рабочие каталоги не экспортируются.");
        if ui.button("Файл в корне проекта").clicked(){
            match project.root(){Ok(root)=>self.transport=root.join("dev-workspace.toml").display().to_string(),Err(e)=>self.message=e}
        }
        self.file_controls(ui);
        ui.checkbox(&mut self.export_env,"Включить переменные окружения (могут содержать секреты!)");
        ui.checkbox(&mut self.import_env,"Импортировать переменные окружения вместе с требованиями");
        ui.horizontal_wrapped(|ui|{
            if ui.button("Экспорт паспорта").clicked(){
                let profile=&project.profiles[index];
                let env=if self.export_env{passport::environment(&profile.variables)}else{Ok(Default::default())};
                match env{
                    Ok(environment)=>self.write(Passport{name:if profile.name.trim().is_empty(){"Профиль".into()}else{profile.name.clone()},requirements:profile.requirements.clone(),environment,..Default::default()}),
                    Err(e)=>self.message=e
                }
            }
            if ui.button("Прочитать паспорт").clicked(){self.read(false);}
        });
        if let Some(p)=self.imported.as_ref().filter(|p|!p.bundle){
            ui.label(format!("Паспорт «{}»: {} требований, {} переменных",p.name,p.requirements.len(),p.environment.len()));
            for(k,v)in &p.requirements{ui.monospace(format!("{k}={v}"));}
            if ui.button("Применить требования (совпадающие будут заменены)").clicked(){
                let p=self.imported.take().unwrap();
                let profile=&mut project.profiles[index];
                profile.requirements.extend(p.requirements);
                if self.import_env {
                    match passport::environment(&profile.variables){
                        Ok(mut env)=>{env.extend(p.environment);profile.variables=env.into_iter().map(|(k,v)|format!("{k}={v}")).collect::<Vec<_>>().join("\n");},
                        Err(e)=>{self.message=format!("Требования добавлены; переменные не изменены: {e}");return;}
                    }
                }
                self.message="Требования добавлены в черновик. Примените профиль; установки автоматически не запускаются.".into();
            }
        }
    }
}
