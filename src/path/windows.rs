use super::{
    layout::{action_button, editor_columns, editor_with_preview, touching_lists},
    scanner::{windows_directory, Preview},
};
use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use eframe::egui;
use rand_core::OsRng;
use serde::{Deserialize,Serialize};
use std::{
    io,
    path::{Path,PathBuf},
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
};
use winreg::{
    enums::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_EXPAND_SZ,
        REG_SZ,
    },
    RegKey, RegValue,
};
use zeroize::Zeroize;

const PASSWORD_KEY: &str = "windows_path_password_v1";
const UNLOCK_TIME: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Scope {
    User,
    Machine,
}

impl Scope {
    fn index(self) -> usize {
        match self {
            Self::User => 0,
            Self::Machine => 1,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::User => "Пользовательский PATH",
            Self::Machine => "Системный PATH",
        }
    }

    fn open(self, access: u32) -> io::Result<RegKey> {
        match self {
            Self::User => {
                RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags("Environment", access)
            }
            Self::Machine => RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(
                r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
                access,
            ),
        }
    }

    fn read(self) -> io::Result<Option<RegValue>> {
        match self.open(KEY_QUERY_VALUE) {
            Ok(key) => read_value(&key),
            Err(error) if self == Self::User && error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn open_for_write(self) -> io::Result<RegKey> {
        let access = KEY_QUERY_VALUE | KEY_SET_VALUE;
        match self.open(access) {
            Err(error) if self == Self::User && error.kind() == io::ErrorKind::NotFound => {
                RegKey::predef(HKEY_CURRENT_USER)
                    .create_subkey_with_flags("Environment", access)
                    .map(|(key, _)| key)
            }
            result => result,
        }
    }
}

fn read_value(key: &RegKey) -> io::Result<Option<RegValue>> {
    match key.get_raw_value("Path") {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn decode(value: &RegValue) -> Result<String, String> {
    if value.vtype != REG_SZ && value.vtype != REG_EXPAND_SZ {
        return Err("Тип значения PATH не поддерживается.".into());
    }
    if value.bytes.len() % 2 != 0 {
        return Err("Некорректная длина данных UTF-16.".into());
    }

    let mut words: Vec<u16> = value
        .bytes
        .chunks_exact(2)
        .map(|part| u16::from_le_bytes([part[0], part[1]]))
        .collect();

    while words.last() == Some(&0) {
        words.pop();
    }
    if words.contains(&0) {
        return Err("В значении PATH есть встроенный нулевой символ.".into());
    }
    String::from_utf16(&words).map_err(|_| "Некорректный UTF-16 в PATH.".into())
}

fn split_path(text: &str) -> Result<Vec<String>, String> {
    if text.is_empty() {
        return Ok(Vec::new());
    }

    let mut entries = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    for (index, ch) in text.char_indices() {
        match ch {
            '"' => quoted = !quoted,
            ';' if !quoted => {
                entries.push(text[start..index].to_owned());
                start = index + 1;
            }
            _ => {}
        }
    }
    if quoted {
        return Err("В PATH есть незакрытая кавычка; запись отключена.".into());
    }
    entries.push(text[start..].to_owned());
    Ok(entries)
}

fn same_value(left: Option<&RegValue>, right: Option<&RegValue>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => left.vtype == right.vtype && left.bytes == right.bytes,
        _ => false,
    }
}

fn validate_entry(entry: &str, expandable: bool) -> Result<(), String> {
    if entry.is_empty()
        || entry.chars().any(|ch| matches!(ch, ';' | '"') || ch.is_control())
    {
        return Err("Введите один каталог без кавычек и точки с запятой.".into());
    }

    let mut parts = entry.split('%');
    let first = parts.next().unwrap_or_default();
    if entry.contains('%') {
        if !expandable {
            return Err("Этот PATH имеет тип REG_SZ: переменные в нём не разворачиваются.".into());
        }
        let suffix: Vec<_> = parts.collect();
        if suffix.len() % 2 != 0 || suffix.iter().step_by(2).any(|name| {
            name.is_empty() || name.contains('/') || name.contains('\\')
        }) {
            return Err("Проверьте запись переменной: используйте %ИМЯ%.".into());
        }
        let starts_with_variable = first.is_empty()
            && suffix.get(1).is_some_and(|tail| {
                tail.is_empty() || tail.starts_with('\\') || tail.starts_with('/')
            });
        if starts_with_variable {
            return Ok(());
        }
    }

    if Path::new(entry).is_absolute() {
        Ok(())
    } else {
        Err("Укажите абсолютный путь, например C:\\Dev\\bin.".into())
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct RawValue { expandable:bool, bytes:Vec<u8> }
impl RawValue {
    fn from_raw(v:&RegValue)->Self{Self{expandable:v.vtype==REG_EXPAND_SZ,bytes:v.bytes.clone()}}
    fn into_raw(self)->RegValue{RegValue { vtype: if self.expandable { REG_EXPAND_SZ } else { REG_SZ }, bytes:self.bytes }}
}
#[derive(Clone,Serialize,Deserialize)]
struct RegistryBackup {schema:u32,scope:Scope,time:u64,before:Option<RawValue>,after:Option<RawValue>}
fn write_backup(scope:Scope,before:Option<&RegValue>,after:Option<&RegValue>)->Result<PathBuf,String>{
    let base=std::env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|p|p.is_absolute()).ok_or("Не задан LOCALAPPDATA; запись PATH отменена.")?;
    let dir=base.join("DevWorkspace").join("registry-backups");
    std::fs::create_dir_all(&dir).map_err(|e|e.to_string())?;
    let path=dir.join(format!("path-{}.ron",crate::environments::model::unique_id()));
    let record=RegistryBackup{schema:1,scope,time:crate::environments::model::now(),before:before.map(RawValue::from_raw),after:after.map(RawValue::from_raw)};
    crate::state::write_manifest(&path,&record)?;
    Ok(path)
}
fn restore_backup(scope:Scope,backup:&RegistryBackup)->Result<PathBuf,String>{
    if backup.schema!=1 || backup.scope!=scope{return Err("Резервная копия относится к другой области PATH или версии схемы.".into());}
    let before=backup.before.clone().map(RawValue::into_raw);
    let after=backup.after.clone().map(RawValue::into_raw);
    if let Some(v)=&before{decode(v)?;} if let Some(v)=&after{decode(v)?;}
    if scope==Scope::Machine && before.as_ref().and_then(|v|decode(v).ok()).is_none_or(|v|v.split(';').all(|s|s.trim().is_empty())){return Err("Пустой системный PATH восстанавливать запрещено.".into());}
    let current=scope.read().map_err(|e|e.to_string())?;
    if !same_value(current.as_ref(),after.as_ref()){return Err("Текущее значение отличается от записи в резервной копии. Восстановление отменено.".into());}
    let saved=write_backup(scope,current.as_ref(),before.as_ref())?;
    let key=scope.open_for_write().map_err(|e|e.to_string())?;
    let recheck=read_value(&key).map_err(|e|e.to_string())?;
    if !same_value(recheck.as_ref(),current.as_ref()){return Err("PATH изменился; восстановление отменено.".into());}
    match &before {
        Some(v)=>key.set_raw_value("Path",v).map_err(|e|e.to_string())?,
        None=>if recheck.is_some(){key.delete_value("Path").map_err(|e|e.to_string())?;},
    }
    let final_value=read_value(&key).map_err(|e|e.to_string())?;
    if !same_value(final_value.as_ref(),before.as_ref()){return Err(format!("Результат не подтверждён. Копия: {}",saved.display()));}
    notify_windows();Ok(saved)
}
struct Draft {
    snapshot: Option<RegValue>,
    original: Vec<String>,
    entries: Vec<String>,
}

impl Draft {
    fn load(scope: Scope) -> Result<Self, String> {
        let snapshot = scope.read().map_err(|error| error.to_string())?;
        let original = match snapshot.as_ref() {
            Some(value) => split_path(&decode(value)?)?,
            None => Vec::new(),
        };
        Ok(Self {
            snapshot,
            entries: original.clone(),
            original,
        })
    }

    fn expandable(&self) -> bool {
        self.snapshot.as_ref().map_or(true, |value| value.vtype == REG_EXPAND_SZ)
    }

    fn add(&mut self, input: &str) -> Result<(), String> {
        let input = input.trim();
        validate_entry(input, self.expandable())?;
        if self.entries.iter().any(|old| old.eq_ignore_ascii_case(input)) {
            return Err("Такая запись уже есть.".into());
        }
        self.entries.push(input.to_owned());
        Ok(())
    }

    fn write(&mut self, scope: Scope) -> Result<PathBuf, String> {
        let io_error = |error: io::Error| {
            if error.kind() == io::ErrorKind::PermissionDenied {
                format!("Windows не разрешила запись: {}.", scope.title())
            } else {
                error.to_string()
            }
        };

        let text = self.entries.join(";");
        if scope == Scope::Machine && text.split(';').all(|part| part.trim().is_empty()) {
            return Err("Пустой системный PATH не будет записан.".into());
        }
        if same_value(self.snapshot.as_ref(), None) && text.is_empty() {
            return Err("Нет изменений для записи.".into());
        }

        let current = scope.read().map_err(io_error)?;
        if !same_value(self.snapshot.as_ref(), current.as_ref()) {
            return Err("PATH изменился вне приложения. Скопируйте нужные записи и перечитайте значение.".into());
        }

        let value = RegValue {
            vtype: if self.expandable() { REG_EXPAND_SZ } else { REG_SZ },
            bytes: text
                .encode_utf16()
                .chain(std::iter::once(0))
                .flat_map(u16::to_le_bytes)
                .collect(),
        };
        let backup=write_backup(scope,current.as_ref(),Some(&value))?;
        let key=scope.open_for_write().map_err(io_error)?;
        let check=read_value(&key).map_err(io_error)?;
        if !same_value(current.as_ref(),check.as_ref()){return Err("PATH изменился после резервирования; запись отменена.".into());}
        key.set_raw_value("Path", &value).map_err(|e|format!("{}; копия: {}",io_error(e),backup.display()))?;
        let check=read_value(&key).map_err(|e|format!("Не удалось подтвердить запись: {e}; копия: {}",backup.display()))?;
        if !same_value(Some(&value),check.as_ref()){return Err(format!("Запись не подтверждена; копия: {}",backup.display()));}
        self.snapshot = Some(value);
        self.original.clone_from(&self.entries);
        notify_windows();
        Ok(backup)
    }
}

/// Считываем актуальные значения реестра для поиска установленных инструментов.
/// Это не изменяет PATH текущего процесса и не использует черновики редактора.
pub(crate) fn registered_path_dirs() -> Vec<std::path::PathBuf> {
    let (machine, user) = registered_paths_by_scope();
    machine.into_iter().chain(user).collect()
}

pub(crate) fn registered_paths_by_scope() -> (Vec<std::path::PathBuf>, Vec<std::path::PathBuf>) {
    let read = |scope| Draft::load(scope).ok().map(|draft| {
        draft.entries.iter().filter_map(|entry| windows_directory(entry, draft.expandable()).ok()).collect()
    }).unwrap_or_default();
    (read(Scope::Machine), read(Scope::User))
}

fn notify_windows() {
    let _ = std::thread::Builder::new()
        .name("path-notify".into())
        .spawn(|| {
            let environment: Vec<u16> = "Environment\0".encode_utf16().collect();
            // Строка остаётся доступной, пока выполняется синхронный вызов.
            unsafe {
                SendMessageTimeoutW(
                    HWND_BROADCAST,
                    WM_SETTINGCHANGE,
                    0,
                    environment.as_ptr() as isize,
                    SMTO_ABORTIFHUNG,
                    500,
                    std::ptr::null_mut(),
                );
            }
        });
}

enum Edit {
    Move(usize, usize),
    Delete(usize),
}

pub(crate) struct Editor {
    scope: Scope,
    drafts: [Option<Result<Draft, String>>; 2],
    verifier: Option<String>,
    unlocked_until: Option<Instant>,
    password: String,
    confirmation: String,
    new_entry: String,
    backup_path:String,
    restore:Option<RegistryBackup>,
    old_password:String,
    next_password:String,
    next_repeat:String,
    confirm_machine: bool,
    message: String,
}

impl Editor {
    pub fn new(storage: Option<&dyn eframe::Storage>) -> Self {
        Self {
            scope: Scope::User,
            drafts: [None, None],
            verifier: storage.and_then(|storage| storage.get_string(PASSWORD_KEY)),
            unlocked_until: None,
            password: String::new(),
            confirmation: String::new(),
            new_entry: String::new(),
            backup_path:String::new(),restore:None,
            old_password:String::new(),next_password:String::new(),next_repeat:String::new(),
            confirm_machine: false,
            message: String::new(),
        }
    }

    fn unlocked(&self) -> bool {
        self.unlocked_until.is_some_and(|until| Instant::now() < until)
    }

    fn lock(&mut self) {
        self.unlocked_until = None;
        self.confirm_machine = false;
        self.password.zeroize();
        self.confirmation.zeroize();
        self.new_entry.clear();
        self.restore=None;
        self.old_password.zeroize();self.next_password.zeroize();self.next_repeat.zeroize();
    }

    pub fn tick(&mut self) {
        if self.unlocked_until.is_some() && !self.unlocked() {
            self.lock();
        }
    }

    fn authenticate(&mut self, frame: &mut eframe::Frame) -> Result<(), String> {
        if self.password.len() > 256 {
            return Err("Пароль слишком длинный.".into());
        }

        if let Some(stored) = &self.verifier {
            let hash = PasswordHash::new(stored)
                .map_err(|_| "Не удалось прочитать настройки защиты PATH.")?;
            Argon2::default()
                .verify_password(self.password.as_bytes(), &hash)
                .map_err(|_| "Неверный пароль.")?;
        } else {
            if self.password.chars().count() < 12 {
                return Err("Задайте пароль не короче 12 символов.".into());
            }
            if self.password != self.confirmation {
                return Err("Пароли не совпадают.".into());
            }

            let storage = frame.storage_mut().ok_or("Хранилище настроек недоступно.")?;
            let salt = SaltString::generate(&mut OsRng);
            let encoded = Argon2::default()
                .hash_password(self.password.as_bytes(), &salt)
                .map_err(|_| "Не удалось настроить защиту.")?
                .to_string();

            storage.set_string(PASSWORD_KEY, encoded.clone());
            storage.flush();
            if storage.get_string(PASSWORD_KEY).as_deref()!=Some(encoded.as_str()){return Err("Хранилище не подтвердило пароль.".into());}
            self.verifier = Some(encoded);
        }

        self.unlocked_until = Some(Instant::now() + UNLOCK_TIME);
        Ok(())
    }

    fn commit(&mut self) -> Result<PathBuf, String> {
        if !self.unlocked() {
            self.lock();
            return Err("Срок разблокировки истёк.".into());
        }
        if !self.confirm_machine {
            return Err("Подтвердите запись выбранного PATH.".into());
        }

        let draft = self.drafts[self.scope.index()]
            .as_mut()
            .and_then(|result| result.as_mut().ok())
            .ok_or("Нет доступного черновика.")?;
        if draft.entries == draft.original {
            return Err("Нет изменений для записи.".into());
        }

        let backup=draft.write(self.scope)?;
        self.backup_path=backup.display().to_string();
        self.lock();
        Ok(backup)
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        frame: &mut eframe::Frame,
        preview: &mut Preview,
    ) {
        self.tick();

        ui.heading("PATH Windows");
        ui.small(
            "Выберите строку в одном из списков. Изменения попадут в Windows \
            только после нажатия «Записать в Windows».",
        );

        for scope in [Scope::User, Scope::Machine] {
            let slot = &mut self.drafts[scope.index()];
            if slot.is_none() {
                *slot = Some(Draft::load(scope));
            }
        }

        let selected_id = ui.make_persistent_id("windows_path_selected_rows");
        let mut selected = ui.ctx().data_mut(|data| {
            data.get_temp::<[Option<usize>; 2]>(selected_id)
                .unwrap_or([None, None])
        });

        if !self.message.is_empty() {
            ui.label(&self.message);
        }

        // Системный и пользовательский списки расположены вплотную.
        let (mut editor, mut below) = editor_with_preview(ui);
        let (mut lists, mut actions) = editor_columns(&mut editor);
        let (mut system, mut user) = touching_lists(&mut lists);

        self.show_scope(
            &mut system,
            Scope::Machine,
            &mut selected[Scope::Machine.index()],
        );
        self.show_scope(
            &mut user,
            Scope::User,
            &mut selected[Scope::User.index()],
        );

        egui::ScrollArea::vertical()
            .id_salt("windows_path_actions")
            .auto_shrink([false, false])
            .show(&mut actions, |ui| {
                self.show_actions(ui, frame, &mut selected);
            });

        let index = self.scope.index();
        let target = selected[index].and_then(|row| {
            let draft = self.drafts[index].as_ref()?.as_ref().ok()?;
            let entry = draft.entries.get(row)?;
            Some(windows_directory(entry, draft.expandable()))
        });
        preview.show(&mut below, target);
        ui.ctx().data_mut(|data| data.insert_temp(selected_id, selected));
    }

    fn select_scope(&mut self, scope: Scope) {
        if self.scope != scope {
            self.lock();
            self.scope = scope;
            self.new_entry.clear();
            self.confirm_machine = false;
            self.message.clear();
        }
    }

    fn show_scope(
        &mut self,
        ui: &mut egui::Ui,
        scope: Scope,
        selected: &mut Option<usize>,
    ) {
        let index = scope.index();
        let mut activate = false;

        ui.push_id(("windows_path_scope", index), |ui| {
            if ui.selectable_label(self.scope == scope, scope.title()).clicked() {
                activate = true;
            }

            match self.drafts[index].as_ref() {
                Some(Ok(draft)) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.small(format!("Записей: {}", draft.entries.len()));
                        if draft.entries != draft.original {
                            ui.strong("Черновик");
                        }
                    });
                    let kind = match draft.snapshot.as_ref() {
                        None => "Переменная не задана",
                        Some(_) if draft.expandable() => "REG_EXPAND_SZ",
                        Some(_) => "REG_SZ",
                    };
                    ui.small(kind).on_hover_text(
                        if draft.expandable() {
                            "Поддерживает %ПЕРЕМЕННЫЕ%"
                        } else {
                            "Обычный текст"
                        },
                    );

                    if selected.is_some_and(|row| row >= draft.entries.len()) {
                        *selected = None;
                    }

                    ui.separator();
                    egui::ScrollArea::both()
                        .id_salt("entries")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if draft.entries.is_empty() {
                                ui.label("Список пуст.");
                            }

                            for (row, entry) in draft.entries.iter().enumerate() {
                                let text = if entry.is_empty() {
                                    "(пустая запись)"
                                } else {
                                    entry.as_str()
                                };
                                let caption = egui::RichText::new(
                                    format!("{}. {text}", row + 1),
                                )
                                .monospace();

                                if ui
                                    .selectable_label(
                                        self.scope == scope && *selected == Some(row),
                                        caption,
                                    )
                                    .on_hover_text(text)
                                    .clicked()
                                {
                                    *selected = Some(row);
                                    activate = true;
                                }
                            }
                        });
                }
                Some(Err(error)) => {
                    *selected = None;
                    ui.label(format!("Не удалось прочитать PATH: {error}"));
                }
                None => {}
            }
        });

        if activate {
            self.select_scope(scope);
        }
    }

    fn show_actions(
        &mut self,
        ui: &mut egui::Ui,
        frame: &mut eframe::Frame,
        selections: &mut [Option<usize>; 2],
    ) {
        ui.strong("Действия");
        ui.small(self.scope.title());

        let scope = self.scope;
        let index = scope.index();
        let selected = &mut selections[index];

        let draft = self.drafts[index].as_ref().and_then(|result| result.as_ref().ok());
        let count = draft.map_or(0, |draft| draft.entries.len());
        let dirty = draft.is_some_and(|draft| draft.entries != draft.original);

        let row = selected.filter(|&row| row < count);
        match row {
            Some(row) => { ui.small(format!("Выбрана строка {}", row + 1)); }
            None => { ui.small("Выберите строку в списке."); }
        }

        let unlocked = self.unlocked();
        let mut edit = None;

        if action_button(ui, unlocked && row.is_some_and(|row| row > 0), "В начало").clicked(){
            if let Some(row)=row {edit=Some(Edit::Move(row,0));}
        }
        if action_button(ui, unlocked && row.is_some_and(|row| row > 0), "Выше").clicked() {
            if let Some(row) = row {
                edit = Some(Edit::Move(row, row - 1));
            }
        }

        if action_button(ui, unlocked && row.is_some_and(|row| row + 1 < count), "Ниже").clicked() {
            if let Some(row) = row {
                edit = Some(Edit::Move(row, row + 1));
            }
        }

        if action_button(ui, unlocked && row.is_some(), "Удалить").clicked() {
            if let Some(row) = row {
                edit = Some(Edit::Delete(row));
            }
        }

        if action_button(ui, draft.is_some(), "Копировать PATH")
            .on_hover_text("Копировать исходное значение выбранного PATH.")
            .clicked()
        {
            if let Some(draft) = draft {
                ui.ctx().copy_text(draft.original.join(";"));
                self.message = "Исходный PATH скопирован.".into();
            }
        }

        if action_button(ui, true, if dirty { "Сбросить и перечитать" } else { "Перечитать PATH" })
            .on_hover_text("Загрузить выбранный PATH из Windows. Черновик будет заменён.")
            .clicked()
        {
            self.drafts[index] = Some(Draft::load(scope));
            *selected = None;
            self.confirm_machine = false;
            self.message.clear();
            return;
        }

        if let Some(edit) = edit {
            if self.unlocked() {
                if let Some(Ok(draft)) = self.drafts[index].as_mut() {
                    match edit {
                        Edit::Move(from, to) => {
                            let item=draft.entries.remove(from);draft.entries.insert(to,item);
                            *selected = Some(to);
                        }
                        Edit::Delete(row) => {
                            draft.entries.remove(row);
                            *selected = draft.entries.len().checked_sub(1)
                                .map(|last| row.min(last));
                        }
                    }
                    self.confirm_machine = false;
                    self.message = "Черновик изменён. В Windows ничего не записано.".into();
                }
            } else {
                self.lock();
                self.message = "Срок разблокировки истёк.".into();
            }
        }

        ui.separator();
        let can_add = self.unlocked() && matches!(&self.drafts[index], Some(Ok(_)));
        ui.add_enabled_ui(can_add, |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.new_entry)
                    .desired_width(f32::INFINITY)
                    .hint_text(r"C:\Dev\bin"),
            );
            if action_button(ui, row.is_some(), "Загрузить для правки").clicked(){
                if let Some(Ok(draft))=&self.drafts[index]{if let Some(row)=row{self.new_entry=draft.entries[row].clone();}}
            }
            if action_button(ui,row.is_some()&&!self.new_entry.trim().is_empty(),"Заменить запись").clicked(){
                if self.unlocked(){
                    if let (Some(row),Some(Ok(draft)))=(row,self.drafts[index].as_mut()){
                        let value=self.new_entry.trim();
                        if let Err(e)=validate_entry(value,draft.expandable()){self.message=e;}
                        else if draft.entries.iter().enumerate().any(|(i,x)|i!=row&&x.eq_ignore_ascii_case(value)){self.message="Такая запись уже есть.".into();}
                        else {draft.entries[row]=value.into();self.confirm_machine=false;self.message="Черновик изменён.".into();}
                    }
                }
            }
            if action_button(ui, !self.new_entry.trim().is_empty(), "Добавить каталог").clicked() {
                if !self.unlocked() {
                    self.lock();
                    self.message = "Срок разблокировки истёк.".into();
                } else if let Some(Ok(draft)) = self.drafts[index].as_mut() {
                    match draft.add(&self.new_entry) {
                        Ok(()) => {
                            *selected = draft.entries.len().checked_sub(1);
                            self.new_entry.clear();
                            self.confirm_machine = false;
                            self.message = "Каталог добавлен в черновик.".into();
                        }
                        Err(error) => self.message = error,
                    }
                }
            }
        });

        let dirty = matches!(
            &self.drafts[index],
            Some(Ok(draft)) if draft.entries != draft.original
        );
        let unlocked = self.unlocked();

        if dirty {
            if let Some(Ok(draft))=&self.drafts[index] {
                egui::CollapsingHeader::new("До / после").show(ui,|ui|{ui.small("Исходное значение");ui.monospace(draft.original.join(";"));ui.small("Предлагаемое значение");ui.monospace(draft.entries.join(";"));});
            }
            ui.small("Используйте только доверенные каталоги.");
            ui.add_enabled(
                unlocked,
                egui::Checkbox::new(&mut self.confirm_machine, "Подтверждаю запись выбранного PATH"),
            );
        }

        if action_button(
            ui,
            unlocked && dirty && self.confirm_machine,
            "Записать в Windows",
        ).clicked() {
            self.message = match self.commit() {
                Ok(path) => format!("{} записан. Копия: {}. Редактор заблокирован.", scope.title(),path.display()),
                Err(error) => error,
            };
        }

        ui.separator();
        ui.strong("Защита редактора");

        if self.unlocked() {
            ui.small("Редактирование разрешено до записи или истечения таймера.");
            if action_button(ui, true, "Заблокировать").clicked() {
                self.lock();
                self.message = "Редактор заблокирован. Черновики сохранены в текущем сеансе.".into();
            }
        } else {
            let setup = self.verifier.is_none();
            ui.add(
                egui::TextEdit::singleline(&mut self.password)
                    .password(true)
                    .desired_width(f32::INFINITY)
                    .hint_text(if setup { "Новый пароль" } else { "Пароль" }),
            );
            if setup {
                ui.add(
                    egui::TextEdit::singleline(&mut self.confirmation)
                        .password(true)
                        .desired_width(f32::INFINITY)
                        .hint_text("Повторите пароль"),
                );
            }
            if action_button(ui, true, if setup { "Задать пароль" } else { "Разблокировать" }).clicked() {
                self.message = match self.authenticate(frame) {
                    Ok(()) => "Редактор разблокирован на 5 минут или до записи.".into(),
                    Err(error) => error,
                };
                self.password.zeroize();
                self.confirmation.zeroize();
            }
        }

        ui.small("Пароль защищает только этот редактор. Права Windows действуют отдельно.");
        ui.separator();ui.strong("Восстановление из резервной копии");
        if ui.add(egui::TextEdit::singleline(&mut self.backup_path).hint_text("Абсолютный путь к копии .ron").desired_width(f32::INFINITY)).changed(){self.restore=None;self.confirm_machine=false;}
        if action_button(ui, self.unlocked()&&!dirty&&!self.backup_path.is_empty(),"Предпросмотр копии").clicked(){
            match crate::state::read_manifest::<RegistryBackup>(Path::new(&self.backup_path)){
                Ok(b) if b.schema==1&&b.scope==scope=>{self.restore=Some(b);self.confirm_machine=false;},
                Ok(_)=>self.message="Несовместимая область или схема.".into(),Err(e)=>self.message=e
            }
        }
        if let Some(b)=&self.restore {
            let describe=|v:&Option<RawValue>|v.clone().map(|r|decode(&r.into_raw()).unwrap_or_else(|e|e)).unwrap_or_else(||"(значение отсутствует)".into());
            ui.small("Ожидаемое текущее значение");ui.monospace(describe(&b.after));
            ui.small("Восстанавливаемое значение");ui.monospace(describe(&b.before));
            ui.checkbox(&mut self.confirm_machine,"Подтверждаю восстановление этих данных");
        }
        if action_button(ui,self.unlocked()&&!dirty&&self.restore.is_some()&&self.confirm_machine,"Восстановить PATH").clicked(){
            if let Some(b)=self.restore.take(){
                match restore_backup(scope,&b){Ok(path)=>{self.drafts[index]=Some(Draft::load(scope));*selected=None;self.lock();self.message=format!("Восстановлено; копия до восстановления: {}",path.display());},Err(e)=>self.message=e}
            }
        }
    }

    pub(crate) fn security_ui(&mut self,ui:&mut egui::Ui,frame:&mut eframe::Frame){
        ui.separator();ui.strong("Защита Windows PATH");
        ui.label(if self.verifier.is_some(){"Пароль установлен"}else{"Пароль ещё не задан. Настройте его во вкладке PATH."});
        if ui.button("Заблокировать редактор").clicked(){self.lock();}
        if self.verifier.is_some(){
            ui.add(egui::TextEdit::singleline(&mut self.old_password).password(true).hint_text("Старый пароль"));
            ui.add(egui::TextEdit::singleline(&mut self.next_password).password(true).hint_text("Новый пароль"));
            ui.add(egui::TextEdit::singleline(&mut self.next_repeat).password(true).hint_text("Повтор нового пароля"));
            if ui.button("Изменить пароль").clicked(){
                let result=(||->Result<(),String>{
                    let hash=PasswordHash::new(self.verifier.as_deref().ok_or("Пароль не задан.")?).map_err(|_|"Невозможно прочитать настройки защиты.")?;
                    Argon2::default().verify_password(self.old_password.as_bytes(),&hash).map_err(|_|"Неверный старый пароль.")?;
                    if self.next_password.chars().count()<12||self.next_password.len()>256||self.next_password!=self.next_repeat{return Err("Новый пароль должен содержать не менее 12 символов, не больше 256 байт и совпадать с повтором.".into());}
                    let salt=SaltString::generate(&mut OsRng);
                    let encoded=Argon2::default().hash_password(self.next_password.as_bytes(),&salt).map_err(|_|"Не удалось создать пароль.")?.to_string();
                    let storage=frame.storage_mut().ok_or("Хранилище недоступно.")?;
                    storage.set_string(PASSWORD_KEY,encoded.clone());storage.flush();
                    if storage.get_string(PASSWORD_KEY).as_deref()!=Some(encoded.as_str()){return Err("Не удалось подтвердить сохранение пароля.".into());}
                    self.verifier=Some(encoded);Ok(())
                })();
                self.lock();self.message=result.map(|_|"Пароль изменён.".into()).unwrap_or_else(|e|e);
            }
        }
        ui.small(&self.message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_preserves_raw_type_and_bytes() {
        let v = RegValue{ vtype: REG_EXPAND_SZ, bytes:vec![65,0,0,0,0,0] };
        let round=RawValue::from_raw(&v).into_raw();
        assert!(same_value(Some(&v),Some(&round)));
    }

    #[test]
    fn preserves_original_delimiters_and_empty_entries() {
        let text = r#"C:\Tools;"C:\SDK;old";;%LOCALAPPDATA%\bin;"#;
        let entries = split_path(text).unwrap();
        assert_eq!(entries.len(), 5);
        assert_eq!(entries.join(";"), text);
    }

    #[test]
    fn rejects_unclosed_quote() {
        assert!(split_path(r#"C:\Tools;"C:\SDK"#).is_err());
    }

    #[test]
    fn validates_new_entries() {
        assert!(validate_entry(r"C:\Dev\bin", false).is_ok());
        assert!(validate_entry(r"%LOCALAPPDATA%\bin", true).is_ok());
        assert!(validate_entry(r"%LOCALAPPDATA%\bin", false).is_err());
        assert!(validate_entry(r"%LOCALAPPDATA%bin", true).is_err());
        assert!(validate_entry(r"C:\A;C:\B", true).is_err());
        assert!(validate_entry(r"relative\bin", true).is_err());
    }
}
