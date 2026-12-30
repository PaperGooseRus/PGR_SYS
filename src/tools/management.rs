//! Интерфейс комплектов, паспорта и дополнительных поставщиков.
use crate::{
    path::tool_key,
    tools::{catalog::{self,Item}, detection::Inventory, diagnostics, packages,
        passport::{self,Bundle,Passport,Requirements}, providers::{self,Action,Operation,Request}, versions::Probes, presentation::{self,Tone}},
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
    pub jump_path: bool,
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
                let mut button=egui::Button::new(label).truncate();
                if self.section==section{button=button.fill(ui.visuals().selection.bg_fill);}
                if ui.add_sized([132.0,32.0],button).clicked(){self.section=section;}
            }
        });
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
                if presentation::action(ui,valid&&supported&&!blocked&&!self.queue.busy()&&!self.confirming(),action.title(),150.0).clicked(){selected=Some(action);}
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

    pub fn bundles(&mut self,ui:&mut egui::Ui,project:&mut Project,index:usize,inventory:Option<&Inventory>,manager:&packages::Manager,probes:&Probes,blocked:bool){
        let mut bundles=passport::builtins();
        let builtin_count=bundles.len();
        bundles.extend(self.bundles.clone());
        self.selected_bundle=self.selected_bundle.min(bundles.len()-1);
        ui.heading("Комплекты инструментов");
        ui.small("Готовность учитывает активный файл и проверенные точные требования.");
        let columns=if ui.available_width()>900.0{3}else if ui.available_width()>500.0{2}else{1};
        for (row, chunk) in bundles.chunks(columns).enumerate(){
            ui.columns(columns,|uis|{
                for (col,bundle) in chunk.iter().enumerate(){
                    let i=row*columns+col;
                    let ui=&mut uis[col];
                    ui.push_id(i,|ui|{
                        let ready=bundle.requirements.iter().filter(|(name,version)|{
                            diagnostics::requirement_status(name,inventory.and_then(|i|i.tools.get(*name)),version,probes).1
                        }).count();
                        let total=bundle.requirements.len();
                        ui.group(|ui|{
                            ui.set_min_width(ui.available_width());
                            let mut button=egui::Button::new(&bundle.name).truncate();
                            if self.selected_bundle==i{button=button.fill(ui.visuals().selection.bg_fill);}
                            if ui.add_sized([ui.available_width(),34.0],button).clicked(){self.selected_bundle=i;}
                            let summary=bundle.requirements.keys().map(String::as_str).collect::<Vec<_>>().join(" · ");
                            ui.add(egui::Label::new(&summary).truncate()).on_hover_text(summary);
                            ui.small(if inventory.is_none(){"Готовность не проверена".to_owned()}else{format!("Готово: {ready} из {total}")});
                            if inventory.is_some()&&total>0{
                                ui.add(egui::ProgressBar::new(ready as f32/total as f32)
                                    .desired_width(ui.available_width()).text(format!("{ready}/{total}")));
                            }else{ui.small("Ожидается инвентаризация");}
                        });
                    });
                }
            });
        }
        ui.separator();
        let bundle=bundles[self.selected_bundle].clone();
        ui.heading(&bundle.name);
        egui::ScrollArea::horizontal().id_salt("bundle_requirements_scroll").show(ui,|ui|{
        egui::Grid::new("bundle_requirements").striped(true).spacing([16.0,7.0]).show(ui,|ui|{
            ui.strong("Команда");ui.strong("Требование");ui.strong("Готовность");ui.end_row();
            for (name,version) in &bundle.requirements{
                let (status,ok)=diagnostics::requirement_status(name,inventory.and_then(|i|i.tools.get(name)),version,probes);
                ui.label(name);ui.label(if version=="*"{"Любая"}else{version});
                presentation::status(ui,status,presentation::requirement_tone(status,ok));ui.end_row();
            }
        });
        });
        ui.horizontal_wrapped(|ui|{
            if presentation::action(ui,true,"Добавить в профиль",190.0).clicked(){
                for (k,v) in &bundle.requirements {project.profiles[index].requirements.entry(k.clone()).or_insert_with(||v.clone());}
                self.message="Требования добавлены; существующие версии сохранены. Примените профиль.".into();
            }
            if presentation::action(ui,!blocked&&!self.queue.busy()&&!self.confirming(),"Установить недостающие",190.0).clicked(){
                self.plan(&bundle.requirements,project,index,inventory,manager);
            }
        });
        ui.separator();
        ui.collapsing("Редактор пользовательского комплекта",|ui|{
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
        });
        ui.separator();
        ui.collapsing("Импорт и экспорт комплектов",|ui|{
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
        });
    }

    pub fn profile(&mut self,ui:&mut egui::Ui,project:&mut Project,index:usize,inventory:Option<&Inventory>,manager:&packages::Manager,probes:&mut Probes,blocked:bool,applied:bool){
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
        let mut ready=0usize;
        let mut issues=Vec::new();
        ui.separator();
        if requirements.is_empty(){ui.small("Требования пока не заданы. Добавьте команду или выберите комплект.");}
        egui::ScrollArea::horizontal().id_salt("profile_requirements_horizontal").show(ui,|ui|{
            egui::Grid::new("profile_requirements").striped(true).spacing([12.0,8.0]).show(ui,|ui|{
                ui.strong("Инструмент");ui.strong("Требуется");ui.strong("Активная версия");ui.strong("Состояние");ui.strong("Действия");ui.end_row();
                for(name,version)in &requirements{
                    let tool=inventory.and_then(|i|i.tools.get(name));
                    let (status,ok)=diagnostics::requirement_status(name,tool,version,probes);
                    if ok{ready+=1;}
                    ui.strong(name);
                    ui.label(if version=="*"{"Любая"}else{version});
                    let file=tool.and_then(|t|t.active.as_ref().or(t.path_candidate.as_ref()));
                    if let Some(file)=file{
                        let result=probes.results.get(file).filter(|r|r.profile_context&&r.arguments.trim()==items.iter().find(|i|i.key()==*name).map(|i|i.args.trim()).unwrap_or("--version"));
                        presentation::version_label(ui,result).on_hover_text(file.display().to_string());
                    }else{ui.small("—");}
                    presentation::status(ui,status,presentation::requirement_tone(status,ok));
                    ui.horizontal(|ui|{
                        if ui.button("Карточка").clicked(){self.jump=Some(name.clone());}
                        if ui.button("Изменить").clicked(){self.requirement_name=name.clone();self.requirement_version=version.clone();}
                        if ui.button("Удалить").clicked(){remove=Some(name.clone());}
                        if let Some(file)=file{
                            if tool.is_some_and(|t|t.locations.iter().any(|l|l.can_probe()&&crate::tools::detection::same_path(&l.file,file))){
                                let args=items.iter().find(|i|i.key()==*name).map(|i|i.args.clone()).unwrap_or("--version".into());
                                probe_jobs.push((file.clone(),args.clone()));
                                if ui.add_enabled(!blocked&&!self.queue.busy()&&!self.confirming()&&!probes.busy(),egui::Button::new("Проверить")).clicked(){
                                    probes.start(ui.ctx(),file.clone(),args,Some((project.clone(),index)));
                                }
                            }
                        }
                    });
                    ui.end_row();
                    for dep in diagnostics::dependencies(name){
                        if inventory.is_some()&&!inventory.and_then(|i|i.tools.get(*dep)).is_some_and(|t|t.active.is_some()||t.path_candidate.is_some()){
                            issues.push(format!("{name}: возможная зависимость {dep} недоступна."));
                        }
                    }
                }
            });
        });
        if let Some(name)=remove{project.profiles[index].requirements.remove(&name);}
        if !requirements.is_empty(){
            if inventory.is_some(){ui.label(format!("Совместимость: {ready} из {}",requirements.len()));}
            else{ui.small("Совместимость ещё не проверена.");}
        }
        ui.horizontal_wrapped(|ui|{
            if presentation::action(ui,!blocked&&!self.queue.busy()&&!self.confirming()&&!probes.busy()&&!probe_jobs.is_empty(),"Проверить окружение",190.0)
                .on_hover_text("Запускает проверку версии всех выбранных доверенных файлов.").clicked(){
                probes.start_many(ui.ctx(),probe_jobs,Some((project.clone(),index)));
            }
            if presentation::action(ui,!blocked&&!self.queue.busy()&&!self.confirming(),"Установить недостающие",190.0).clicked(){
                self.plan(&requirements,project,index,inventory,manager);
            }
            if presentation::action(ui,true,"Настроить PATH",190.0).clicked(){self.jump_path=true;}
            if presentation::action(ui,applied,"Терминал профиля",190.0)
                .on_hover_text("Примените профиль перед запуском терминала.").clicked(){
                self.message=match crate::workspace::open_terminal(project,&project.profiles[index]){
                    Ok(())=>"Команда терминала запущена.".into(),Err(error)=>error
                };
            }
        });
        ui.separator();
        ui.collapsing(format!("Диагностика PATH и зависимостей ({})",inventory.map(|i|i.issues.len()).unwrap_or(0)+issues.len()),|ui|{
        for issue in &issues{presentation::status(ui,issue,Tone::Warning);}
        if let Some(inventory)=inventory{
            if let Some(error)=&inventory.profile_error{ui.label(error);}
            for issue in &inventory.issues{ui.label(issue);}
            if inventory.issues.is_empty()&&inventory.profile_error.is_none(){ui.small("Проблемы PATH и закреплений не обнаружены.");}
        }else{ui.small("Ожидается проверка файлов.");}
        let mut shown=BTreeSet::new();
        for item in &items{
            for package in item.packages{
                if !shown.insert(package.id){continue;}
                if let Some(rows)=manager.registered(package.id){
                    for row in rows.iter().filter(|r|r.available.is_some()){
                        ui.small(format!("Обновление WinGet: {} → {}",package.title,row.available.as_deref().unwrap_or("")));
                    }
                }
            }
        }
        });
        ui.separator();
        ui.collapsing("Переносимый паспорт проекта",|ui|{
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
        });
    }
}
