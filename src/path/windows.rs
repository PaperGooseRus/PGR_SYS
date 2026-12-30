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
use std::{
    io,
    path::Path,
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

#[derive(Clone, Copy, PartialEq, Eq)]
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

    fn write(&mut self, scope: Scope) -> Result<(), String> {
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
            return Ok(());
        }

        let key = scope.open_for_write().map_err(io_error)?;
        let current = read_value(&key).map_err(io_error)?;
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
        key.set_raw_value("Path", &value).map_err(io_error)?;
        self.snapshot = Some(value);
        self.original.clone_from(&self.entries);
        notify_windows();
        Ok(())
    }
}

/// Считываем актуальные значения реестра для поиска установленных инструментов.
/// Это не изменяет PATH текущего процесса и не использует черновики редактора.
pub(crate) fn registered_path_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    for scope in [Scope::Machine, Scope::User] {
        if let Ok(draft) = Draft::load(scope) {
            dirs.extend(draft.entries.iter()
                .filter_map(|entry| windows_directory(entry, draft.expandable()).ok()));
        }
    }
    dirs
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
            self.verifier = Some(encoded);
        }

        self.unlocked_until = Some(Instant::now() + UNLOCK_TIME);
        Ok(())
    }

    fn commit(&mut self) -> Result<(), String> {
        if !self.unlocked() {
            self.lock();
            return Err("Срок разблокировки истёк.".into());
        }
        if self.scope == Scope::Machine && !self.confirm_machine {
            return Err("Подтвердите запись системного PATH.".into());
        }

        let draft = self.drafts[self.scope.index()]
            .as_mut()
            .and_then(|result| result.as_mut().ok())
            .ok_or("Нет доступного черновика.")?;
        if draft.entries == draft.original {
            return Err("Нет изменений для записи.".into());
        }

        draft.write(self.scope)?;
        self.lock();
        Ok(())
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
                            draft.entries.swap(from, to);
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

        if scope == Scope::Machine && dirty {
            ui.small("Используйте только доверенные каталоги.");
            ui.add_enabled(
                unlocked,
                egui::Checkbox::new(&mut self.confirm_machine, "Подтверждаю запись системного PATH"),
            );
        }

        if action_button(
            ui,
            unlocked && dirty && (scope == Scope::User || self.confirm_machine),
            "Записать в Windows",
        ).clicked() {
            self.message = match self.commit() {
                Ok(()) => format!("{} записан. Редактор заблокирован.", scope.title()),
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
