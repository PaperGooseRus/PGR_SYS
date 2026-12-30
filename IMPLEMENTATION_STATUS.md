# Отчёт о реализации и трассировке Dev Workspace 1.0

**База:** 0.3.0 + ранее выданные исправления окружений. **Дата:** 30.12.2026. **Цель:** Windows 11 x64. **Приёмка: не выполнена.**

ТЗ: Dev_Workspace_Technical_Specification.md, редакция 1.0, §11.1. IDs UX/FN/AT перенесены из исходной матрицы. Статусы ниже — только оценка наличия механизмов в исходниках, не результаты выполнения тестов.

- **Д** — механизм добавлен/доработан в данном patch; даже при отсутствии известного пробела не означает полного соответствия всем подпунктам.
- **С** — механизм сохранён из ранее выданных исходников.
- **Ч** — частично покрыто; указана существенная незакрытая часть.
- Для **всех** AT: **NOT RUN** (Rust/Cargo и Windows отсутствуют). Ни один E1–E5 gate не закрыт.

## Функциональные требования — 63 строки

| FR | Приоритет / этап | UX | FN (контракт ТЗ) | AT (NOT RUN) | Код | Механизм / место | Ограничения |
|---|---|---|---|---|---|---|---|
| FR-CM-01 Выбор проекта, профиля и навигация | M / E1 | UX-CM-01 | FN-CM-01.1, FN-CM-01.2 | AT-CM-01.A, AT-CM-01.B | Д | workspace_ui.rs: App::top/sidebar, choose_project/use_profile; workspace_screens.rs | Контекст, навигация, сохранение выбора; фильтры не полностью раздельны по проектам. |
| FR-CM-02 Единый черновик и применение | M / E1 | UX-CM-02 | FN-CM-02.1, FN-CM-02.2, FN-CM-02.3 | AT-CM-02.A, AT-CM-02.B | Д | workspace_ui.rs: apply_draft/discard_draft; state.rs: validate_project/revision/save | Общий черновик, подтверждение при переходе проекта и выходе; eframe flush без durable-ack. |
| FR-CM-03 Согласование внешних действий | M / E1 | UX-CM-03 | FN-CM-03.1, FN-CM-03.2 | AT-CM-03.A, AT-CM-03.B | Ч | runs.rs: LaunchPlan; path/windows.rs; tools/management.rs; environments/ui.rs | Отдельные подтверждения; терминал в старых панелях и поставщики ещё используют отдельные механизмы без единого grant registry. |
| FR-CM-04 Фоновое выполнение и привязка результата | M / E1 | UX-CM-04 | FN-CM-04.1, FN-CM-04.2, FN-CM-04.3 | AT-CM-04.A, AT-CM-04.B | Ч | workspace_ui.rs: poll; background.rs; runs.rs; tools/ui.rs; environments/ui.rs | Контекстный опрос, ID запусков, поколения проверки; единой типизированной очереди операций нет. |
| FR-CM-05 Журнал и единая диагностика | M / E5 | UX-CM-05 | FN-CM-05.1, FN-CM-05.2, FN-CM-05.3 | AT-CM-05.A, AT-CM-05.B | Ч | state.rs: JournalEntry/record; workspace_screens.rs: journal_table; settings_screen.rs | Общий журнал с фильтром и экспортом; операции провайдера/шаблона ещё имеют собственный подробный журнал. |
| FR-CM-06 Состояние и обновление представлений | M / E1 | UX-CM-06 | FN-CM-06.1, FN-CM-06.2, FN-CM-06.3 | AT-CM-06.A, AT-CM-06.B | Ч | workspace_ui.rs: poll; tools/ui.rs: invalidate; environments/ui.rs: scope_changed | Сброс результатов и планов при смене контекста; отдельные layout/filter state по всем контекстам не реализованы. |
| FR-PR-01 Реестр и поиск проектов | M / E1 | UX-PR-01 | FN-PR-01.1, FN-PR-01.2 | AT-PR-01.A, AT-PR-01.B | Д | workspace_screens.rs: project_list | Реестр, поиск, сортировка, состояние корня. |
| FR-PR-02 Создание и изменение проекта | M / E1 | UX-PR-02 | FN-PR-02.1, FN-PR-02.2, FN-PR-02.3 | AT-PR-02.A, AT-PR-02.B | Д | workspace_screens.rs: project_detail; state.rs: validate_project | Паспорт, создание и сохранение, проверка канонического дубликата корня. |
| FR-PR-03 Дублирование и удаление проекта | M / E1 | UX-PR-03 | FN-PR-03.1, FN-PR-03.2, FN-PR-03.3 | AT-PR-03.A, AT-PR-03.B | Д | state.rs: duplicate_project; workspace_screens.rs: handle_project_action | Новые ID; удаляется запись, не файловая система; локальные параметры исключаются. |
| FR-PR-04 Управление профилями проекта | M / E1 | UX-PR-04 | FN-PR-04.1, FN-PR-04.2, FN-PR-04.3 | AT-PR-04.A, AT-PR-04.B | Д | workspace_screens.rs: profile_table/handle_project_action; state.rs: duplicate_profile | Создание, копирование, порядок, удаление, ID, ревизии. |
| FR-PR-05 Обзор готовности проекта | M / E2 | UX-PR-05 | FN-PR-05.1, FN-PR-05.2 | AT-PR-05.A, AT-PR-05.B | Ч | workspace_screens.rs: project_detail/project_quick; tools/ui.rs: readiness | Карточки и доступные свидетельства; агрегированный критерий всех обязательных компонентов отсутствует. |
| FR-PR-06 Быстрые действия проекта | M / E3 | UX-PR-06 | FN-PR-06.1, FN-PR-06.2, FN-PR-06.3 | AT-PR-06.A, AT-PR-06.B | Д | workspace_screens.rs: project_quick/prepare_current_launch | Переходы к VS Code, задачам, PATH; терминал с отдельным подтверждением. |
| FR-PR-07 Переносимый паспорт проекта | M / E5 | UX-PR-07 | FN-PR-07.1, FN-PR-07.2, FN-PR-07.3 | AT-PR-07.A, AT-PR-07.B | Ч | state.rs: Passport/project_passport/import_project; settings_screen.rs | RON, предпросмотр, новый ID. Выбор состава и всех переносимых ресурсов пока ограничен; raw-файлы намеренно исключены. |
| FR-PA-01 Просмотр Windows PATH двух областей | M / E2 | UX-PA-01 | FN-PA-01.1, FN-PA-01.2 | AT-PA-01.A, AT-PA-01.B | С | path/windows.rs; path/layout.rs | Смежные списки и отдельные области; проверка геометрии Windows не выполнена. |
| FR-PA-02 Инспектор выбранной записи PATH | M / E2 | UX-PA-02 | FN-PA-02.1, FN-PA-02.2, FN-PA-02.3 | AT-PA-02.A, AT-PA-02.B | С | path/scanner.rs: Preview; path/layout.rs | Содержимое каталога под выбранной записью; асинхронный инспектор. |
| FR-PA-03 Редактор PATH профиля | M / E2 | UX-PA-03 | FN-PA-03.1, FN-PA-03.2 | AT-PA-03.A, AT-PA-03.B | Д | workspace_ui.rs: profile_path_page; workspace.rs: Profile | Добавление, редактирование, порядок, в начало, изоляция. |
| FR-PA-04 Итоговый PATH и порядок разрешения | M / E2 | UX-PA-04 | FN-PA-04.1, FN-PA-04.2 | AT-PA-04.A, AT-PA-04.B | Д | workspace_ui.rs: effective_path_page; path.rs: path_rows/Resolver | Итоговый порядок и выбор сохранённого/черновика; текущий PATH процесса не обновляется автоматически. |
| FR-PA-05 Поиск команды и приоритет версий | M / E2 | UX-PA-05 | FN-PA-05.1, FN-PA-05.2, FN-PA-05.3 | AT-PA-05.A, AT-PA-05.B | С | path.rs: Resolver; workspace_ui.rs: effective_path_page | Команда, кандидаты, pin, найденный файл и обёртки. |
| FR-PA-06 Черновик и защита глобального PATH Windows | M / E2 | UX-PA-06 | FN-PA-06.1, FN-PA-06.2, FN-PA-06.3 | AT-PA-06.A, AT-PA-06.B | Д | path/windows.rs: Editor::lock/authenticate/commit/security_ui | Разблокировка отдельной области, таймер, подтверждение записи обеих областей, изменение пароля. |
| FR-PA-07 Безопасная запись, резервирование и восстановление реестра | M / E2 | UX-PA-07 | FN-PA-07.1, FN-PA-07.2 | AT-PA-07.A, AT-PA-07.B | Д | path/windows.rs: RegistryBackup/write_backup/restore_backup/Draft::write | Точные raw bytes и тип, отсутствующее значение, recheck, readback; registry adapter fake tests отсутствуют. |
| FR-TO-01 Каталог и пользовательские инструменты | M / E3 | UX-TO-01 | FN-TO-01.1, FN-TO-01.2 | AT-TO-01.A, AT-TO-01.B | Д | tools/catalog.rs; tools/ui.rs: StatusFilter/catalog_page | Каталог, категории, ручные команды, новые фильтры. |
| FR-TO-02 Обнаружение файлов и установок | M / E3 | UX-TO-02 | FN-TO-02.1, FN-TO-02.2 | AT-TO-02.A, AT-TO-02.B | Д | tools/detection.rs: Input/scan; tools/ui.rs | Поиск в известных местах и PATH, контекст ID, пакеты отдельно. |
| FR-TO-03 Фактические версии и история проверок | M / E3 | UX-TO-03 | FN-TO-03.1, FN-TO-03.2 | AT-TO-03.A, AT-TO-03.B | Ч | tools/versions.rs: Stamp/Probes::get; tools/presentation.rs | Дата и идентичность файла, отсутствие fallback в global при невалидном профиле; долговременная история проверок версий не реализована. |
| FR-TO-04 Регистрация версии, pin и порядок каталогов | M / E3 | UX-TO-04 | FN-TO-04.1, FN-TO-04.2 | AT-TO-04.A, AT-TO-04.B | С | tools/detection.rs; tools/ui.rs; path.rs | Ручная регистрация, pin и порядок разрешения. |
| FR-TO-05 Страница «Установленные»: доказательства и обновления | M / E3 | UX-TO-05 | FN-TO-05.1, FN-TO-05.2 | AT-TO-05.A, AT-TO-05.B | С | tools/ui.rs: Section::Installed; tools/packages.rs | Свидетельства установленного и обновления WinGet. |
| FR-TO-06 Поставщики пакетов и допустимые операции | M / E3 | UX-TO-06 | FN-TO-06.1, FN-TO-06.2, FN-TO-06.3 | AT-TO-06.A, AT-TO-06.B | Ч | tools/providers.rs; tools/packages.rs; tools/management.rs | Сохранены известные адаптеры и допустимые команды; отдельный реестр доверия с идентичностью всех менеджеров ещё не общий. |
| FR-TO-07 Установка, обновление, удаление пакетов | M / E3 | UX-TO-07 | FN-TO-07.1, FN-TO-07.2 | AT-TO-07.A, AT-TO-07.B | С | tools/packages.rs; tools/providers.rs; tools/management.rs | Подтверждённые операции; реальные установки не выполнялись. |
| FR-TO-08 Очередь операций и массовая установка | M / E3 | UX-TO-08 | FN-TO-08.1, FN-TO-08.2 | AT-TO-08.A, AT-TO-08.B | С | tools/providers.rs: Queue; tools/management.rs | Массовый план, очередь, остановка при ошибке; нет общего RunId для провайдеров. |
| FR-TO-09 Комплекты инструментов | M / E3 | UX-TO-09 | FN-TO-09.1, FN-TO-09.2, FN-TO-09.3 | AT-TO-09.A, AT-TO-09.B | С | tools/passport.rs; tools/management.rs | Комплекты и требования. |
| FR-TO-10 Требования профиля, диагностика и подготовка установки | M / E3 | UX-TO-10 | FN-TO-10.1, FN-TO-10.2, FN-TO-10.3 | AT-TO-10.A, AT-TO-10.B | Д | tools/diagnostics.rs; tools/management.rs; tools/ui.rs: readiness | Диагностика, корректное различение «не найден» и отсутствия, проверка версий. |
| FR-TO-11 Паспорт инструментов и комплектов | M / E5 | UX-TO-11 | FN-TO-11.1, FN-TO-11.2, FN-TO-11.3 | AT-TO-11.A, AT-TO-11.B | Д | tools/management.rs; tools/passport.rs | TOML требований/комплектов; локальные значения больше не экспортируются и игнорируются при импорте старых паспортов. |
| FR-EN-01 Библиотека и жизненный цикл шаблонов | M / E4 | UX-EN-01 | FN-EN-01.1, FN-EN-01.2, FN-EN-01.3, FN-EN-01.4 | AT-EN-01.A, AT-EN-01.B | С | environments/model.rs; environments/ui.rs; environments/store.rs | Библиотека и ревизии, снимок в Profile. |
| FR-EN-02 Создание шаблона из профиля и выбор состава | M / E4 | UX-EN-02 | FN-EN-02.1, FN-EN-02.2 | AT-EN-02.A, AT-EN-02.B | Ч | environments/ui.rs: template_page; environments/model.rs | Шаблон из профиля; детальный выбор отдельных ресурсов и исключений требует развития. |
| FR-EN-03 Редактор компонентов и переносимых ресурсов | M / E4 | UX-EN-03 | FN-EN-03.1, FN-EN-03.2, FN-EN-03.3 | AT-EN-03.A, AT-EN-03.B | С | environments/ui.rs; environments/templates.rs; environments/model.rs | Редактор компонентов и допускаемых текстовых ресурсов. |
| FR-EN-04 Привязка ревизии и локальные переопределения | M / E4 | UX-EN-04 | FN-EN-04.1, FN-EN-04.2, FN-EN-04.3, FN-EN-04.4 | AT-EN-04.A, AT-EN-04.B | Д | environments/model.rs: Binding::attach; environments/ui.rs: composition | Снимок, локальные переопределения, стабильные ID добавленных задач, предпросмотр merge; удаление старых элементов не автоматическое. |
| FR-EN-05 Рабочая среда профиля и локальные параметры | M / E4 | UX-EN-05 | FN-EN-05.1, FN-EN-05.2, FN-EN-05.3 | AT-EN-05.A, AT-EN-05.B | Ч | workspace.rs: profile_command/task_command; workspace_screens.rs: session_ui; runs.rs | Маскированные сеансовые переменные для задач, рабочие каталоги и локальные значения. Терминал/прочие адаптеры ещё не используют общий session context. |
| FR-EN-06 Проверка и подключение виртуального окружения | M / E4 | UX-EN-06 | FN-EN-06.1, FN-EN-06.2, FN-EN-06.3 | AT-EN-06.A, AT-EN-06.B | С | environments/operations.rs: environment; environments/ui.rs: virtual_page | Проверка структуры и подключение. |
| FR-EN-07 Создание и безопасное пересоздание Python/uv | M / E4 | UX-EN-07 | FN-EN-07.1, FN-EN-07.2 | AT-EN-07.A, AT-EN-07.B | Д | environments/operations.rs: create; environments/ui.rs: virtual_page | Новый каталог, Python/uv, сохранённый профиль, без удаления старых venv. |
| FR-EN-08 Зависимости и соответствие lock-файлу | M / E4 | UX-EN-08 | FN-EN-08.1, FN-EN-08.2, FN-EN-08.3 | AT-EN-08.A, AT-EN-08.B | С | environments/operations.rs: inspect/sync; tools/packages.rs: query | pip check/list и uv --locked; полная структурная диагностика зависимостей ограничена CLI-выводом. |
| FR-EN-09 Нативные профили VS Code и запуск редактора | M / E4 | UX-EN-09 | FN-EN-09.1, FN-EN-09.2, FN-EN-09.3 | AT-EN-09.A, AT-EN-09.B | Д | environments/ui.rs: code_page; environments/operations.rs: code | CLI, имя профиля, контроль подтверждения и сохранённой ревизии; нативный импорт .code-profile выполняется в VS Code. |
| FR-EN-10 Расширения VS Code и настройки editor/workspace | M / E4 | UX-EN-10 | FN-EN-10.1, FN-EN-10.2, FN-EN-10.3, FN-EN-10.4 | AT-EN-10.A, AT-EN-10.B | С | environments/ui.rs; environments/templates.rs; environments/operations.rs | Расширения, настройки и файлы .vscode. |
| FR-EN-11 Форматирование, статический анализ и документация | M / E4 | UX-EN-11 | FN-EN-11.1, FN-EN-11.2 | AT-EN-11.A, AT-EN-11.B | С | environments/templates.rs; environments/operations.rs: quality_task | clang-format, clang-tidy, Doxygen/Graphviz. |
| FR-EN-12 Сборка, CMake/Ninja, SDK и тестирование | M / E4 | UX-EN-12 | FN-EN-12.1, FN-EN-12.2, FN-EN-12.3 | AT-EN-12.A, AT-EN-12.B | Д | environments/templates.rs: tasks/generate; workspace_screens.rs: task_editor | CMake/Ninja/CTest и локальные SDK/настройки, задачи со ссылкой на шаблон. |
| FR-EN-13 CI/CD как отдельный компонент | M / E4 | UX-EN-13 | FN-EN-13.1, FN-EN-13.2, FN-EN-13.3 | AT-EN-13.A, AT-EN-13.B | С | environments/templates.rs; environments/ui.rs | GitHub/GitLab CI, генерация файлов без запуска удалённого CI. |
| FR-EN-14 Детерминированный план файлов | M / E4 | UX-EN-14 | FN-EN-14.1, FN-EN-14.2, FN-EN-14.3 | AT-EN-14.A, AT-EN-14.B | Д | environments/apply.rs: prepare; environments/ui.rs: preview/plan_ui | Предпросмотр полного набора; привязка плана к контексту и сохранённому профилю. |
| FR-EN-15 Решения по конфликтам, запись и резервные копии | M / E4 | UX-EN-15 | FN-EN-15.1, FN-EN-15.2, FN-EN-15.3 | AT-EN-15.A, AT-EN-15.B | С | environments/apply.rs: apply; environments/ui.rs: plan_ui | Решения конфликтов, альтернативные файлы, повторное чтение и резервирование. |
| FR-EN-16 История, восстановление, сравнение применения | M / E5 | UX-EN-16 | FN-EN-16.1, FN-EN-16.2, FN-EN-16.3 | AT-EN-16.A, AT-EN-16.B | Ч | environments/apply.rs: restore/recover; environments/ui.rs: history_page | Восстановление с проверкой конфликтов; единый журнал/фильтр и полный diff истории ещё не объединены. |
| FR-EN-17 Импорт, экспорт и перенос шаблона | M / E5 | UX-EN-17 | FN-EN-17.1, FN-EN-17.2, FN-EN-17.3 | AT-EN-17.A, AT-EN-17.B | С | environments/store.rs: import/export; environments/ui.rs | Перенос RON, ресурсов и VS Code profile; raw-ресурсы требуют пользовательской проверки секретов. |
| FR-PS-01 Редактор задач профиля | M / E4 | UX-PS-01 | FN-PS-01.1, FN-PS-01.2 | AT-PS-01.A, AT-PS-01.B | Д | workspace_screens.rs: task_editor; workspace.rs: Task::argv | CRUD задач, группы, argv, рабочая папка, переменные, происхождение. |
| FR-PS-02 Контекст и предпросмотр запуска | M / E4 | UX-PS-02 | FN-PS-02.1, FN-PS-02.2 | AT-PS-02.A, AT-PS-02.B | Д | runs.rs: LaunchPlan::build/command/with_session; workspace_screens.rs: show_launch_dialog | План с ревизией, аргументами, PATH, cwd, файлом, именами env; повторная проверка; ограниченная идентичность metadata. |
| FR-PS-03 Исполнение задачи и владельцы запуска | M / E4 | UX-PS-03 | FN-PS-03.1, FN-PS-03.2, FN-PS-03.3 | AT-PS-03.A, AT-PS-03.B | Д | runs.rs: Service::launch/poll/conflict; workspace.rs: Running | RunId, PID, время, код, независимые корни; конфликт общего корня. Отдельные CLI окружения ещё не все используют Service. |
| FR-PS-04 Вывод и измерение ресурсов | M / E4 | UX-PS-04 | FN-PS-04.1, FN-PS-04.2 | AT-PS-04.A, AT-PS-04.B | Ч | workspace.rs: Running::output_channel; workspace_screens.rs: active_runs | Потоки, пауза, автопрокрутка, поиск, CPU и ОЗУ; представление логов после маскирования ограничено, не все метрики дерева. |
| FR-PS-05 Дерево процессов и остановка своей задачи | M / E4 | UX-PS-05 | FN-PS-05.1, FN-PS-05.2 | AT-PS-05.A, AT-PS-05.B | Д | workspace.rs: Job/Running::stop/graceful_stop; workspace_screens.rs: stop_dialog | Дерево, собственный managed process, Unix SIGTERM; Windows мягкая остановка явно не поддержана. PID внешнего процесса не останавливается. |
| FR-PS-06 История запусков и повторный запуск | M / E5 | UX-PS-06 | FN-PS-06.1, FN-PS-06.2 | AT-PS-06.A, AT-PS-06.B | Д | runs.rs: Record/snapshot; workspace_screens.rs: run_history | Локальная история и повтор только с текущей ревизией и новым подтверждением. |
| FR-PO-01 Список локальных сокетов | M / E5 | UX-PO-01 | FN-PO-01.1, FN-PO-01.2 | AT-PO-01.A, AT-PO-01.B | Д | workspace.rs: local_sockets; workspace_screens.rs: SocketSnapshot/ports_page | TCP LISTEN/UDP bind, IPv4/IPv6, фильтр, ошибки и partial. |
| FR-PO-02 Ожидаемые порты профиля | M / E5 | UX-PO-02 | FN-PO-02.1, FN-PO-02.2 | AT-PO-02.A, AT-PO-02.B | Д | workspace.rs: PortExpectation; workspace_screens.rs: port_expectations | CRUD и привязка TaskId, валидация и миграция. |
| FR-PO-03 Владелец и диагностика конфликтов | M / E5 | UX-PO-03 | FN-PO-03.1, FN-PO-03.2 | AT-PO-03.A, AT-PO-03.B | Ч | runs.rs: owns_pid/owner; workspace_screens.rs: socket_owner/ports_page | PID + creation time для корневого процесса; потомки и dual-stack overlap не полностью классифицированы. |
| FR-PO-04 Обновление, наблюдение и переход к задаче | M / E5 | UX-PO-04 | FN-PO-04.1, FN-PO-04.2 | AT-PO-04.A, AT-PO-04.B | Д | workspace_ui.rs: poll; workspace_screens.rs: refresh_ports/ports_page | Автообновление, timestamp/stale, переход к подтверждённой задаче. |
| FR-ST-01 Внешний вид и адаптивность | S / E5 | UX-ST-01 | FN-ST-01.1, FN-ST-01.2 | AT-ST-01.A, AT-ST-01.B | Д | settings_screen.rs: ui_settings/apply_visuals; workspace_ui.rs: sidebar; main.rs | Тема/масштаб/compact/min window; размеры и keyboard приёмка не выполнены. |
| FR-ST-02 Политика фоновых операций и журналов | M / E5 | UX-ST-02 | FN-ST-02.1, FN-ST-02.2 | AT-ST-02.A, AT-ST-02.B | Ч | state.rs: Settings; settings_screen.rs: policy_settings; workspace.rs: READ_TIMEOUT; tools/packages.rs | Лимиты журнала и запусков, периоды, timeout версии; не единая политика всех внешних адаптеров. |
| FR-ST-03 Хранилище, миграция и диагностика данных | M / E1 | UX-ST-03 | FN-ST-03.1, FN-ST-03.2, FN-ST-03.3 | AT-ST-03.A, AT-ST-03.B | Д | state.rs: load/save/migrate; workspace_ui.rs: load_state; settings_screen.rs: storage_settings | Старые ключи, режим read-only при повреждении, исходный recovery; тесты миграции не запускались. |
| FR-ST-04 Резервирование и восстановление данных приложения | M / E5 | UX-ST-04 | FN-ST-04.1, FN-ST-04.2, FN-ST-04.3 | AT-ST-04.A, AT-ST-04.B | Ч | state.rs: Backup/prepare_restore/restore_keys; settings_screen.rs: start_backup/confirm_restore/poll_data | План и recovery-файл, readback; неполный перенос raw ресурсов, отсутствует гарантированная атомарность всех ключей. |
| FR-ST-05 Безопасность, локальное доверие, диагностика версии | M / E5 | UX-ST-05 | FN-ST-05.1, FN-ST-05.2, FN-ST-05.3 | AT-ST-05.A, AT-ST-05.B | Ч | settings_screen.rs: security_settings/about_settings; path/windows.rs: security_ui | Пароль и отзыв локальной регистрации, диагностика; общего trust/grant реестра с file identity пока нет. |

## Нефункциональные требования — 12 строк

| NFR | Исходники и ограничение | AT | Статус |
|---|---|---|---|
| NFR-01 | Единый Resolver и отдельные state/runs/ui; не все provider/quality операции переведены на общий сервис. | AT-NF-01 | NOT RUN |
| NFR-02 | Фоновые workers поиска/портов/данных; реестр/password hashing, sysinfo sampling и часть filesystem metadata всё ещё синхронные. p95 не измерялся. | AT-NF-02 | NOT RUN |
| NFR-03 | Отдельные подтверждения; требуется общий grant registry, полная проверка идентичности менеджеров и тесты отказа прав. | AT-NF-03 | NOT RUN |
| NFR-04 | Stale check/backup/readback registry, существующий file guard. Fake adapters и все сценарии отказа не проверены. | AT-NF-04 | NOT RUN |
| NFR-05 | Session env только память задач, маскирование известных значений, portable excludes; произвольные пользовательские строки/вывод могут содержать неизвестные секреты. | AT-NF-05 | NOT RUN |
| NFR-06 | Миграция предыдущих ключей и read-only; eframe flush не даёт подтверждения физического носителя. | AT-NF-06 | NOT RUN |
| NFR-07 | Семь вкладок, compact, масштаб и смежный PATH; матрица экрана/DPI и полная клавиатурная доступность не проверены. | AT-NF-07 | NOT RUN |
| NFR-08 | Bounded task logs, лимит read-only output, scoped probes и history. Все адаптеры с неограниченным mutating CLI output ещё не унифицированы. | AT-NF-08 | NOT RUN |
| NFR-09 | Resolver pin, evidence file stamp, PID + start_time и TCP/UDP; отдельные случаи partial registry/dual-stack/child owner требуют развития. | AT-NF-09 | NOT RUN |
| NFR-10 | Снимки и merge по имени, file Same и apply без автозапуска; идемпотентность нуждается в интеграционных испытаниях. | AT-NF-10 | NOT RUN |
| NFR-11 | Добавлены unit-тесты; fake Registry/FileSystem/Provider/Process/Socket/Clock в полном объёме не реализованы. Cargo отсутствует. | AT-NF-11 | NOT RUN |
| NFR-12 | Снимок шаблона и portable manifest; полный перенос raw resources в app backup не входит в текущую реализацию, нужно отдельное решение о включении с предпросмотром. | AT-NF-12 | NOT RUN |

## Испытания и фактические результаты

| Проверка | Ожидается | Фактический результат | Verdict |
|---|---|---|---|
| cargo check --locked | Успешная компиляция | cargo: command not found | NOT RUN |
| cargo test --locked | Unit/integration assertions | cargo: command not found | NOT RUN |
| cargo run --locked | Запуск GUI на Windows | cargo: command not found; Windows недоступна | NOT RUN |
| S-01...S-06 | Сквозные сценарии по ТЗ | Не запускались | NOT RUN |
| git diff --check | Нет замечаний whitespace | Проверено без ошибок | PASS (только статическая проверка, не AT) |
| Лексическая проверка Rust-скобок | Сбалансированные delimiters | Pygments: без ошибок | PASS (не синтаксический парсер Rust) |
| Cargo.toml / Cargo.lock | Полное совпадение с базой | Не изменены | PASS (статически) |

Не выполнялись: Windows PATH write/restore, установщики, запуск venv/VS Code/CI, сетевые/процессные интеграционные сценарии. Не заявляется отсутствие ошибок компиляции. После сборки на Windows выполните весь план README и заполните AT со скриншотами/логами и фактическими verdict.

## Реализационные решения и незакрытые результаты

- Сохраняется Rust/eframe, исходные версии зависимостей и старые ключи. Полный паспорт/копия RON; комплекты TOML. Модель задач/проектов расширена с serde default.
- Параллельные запуски разрешаются между независимыми корнями; общие/вложенные корни блокируются консервативно. Метаданные файла не защищают от злонамеренной подмены с тем же размером/mtime.
- Системные/пакетные/файловые операции не унифицированы в единой persisted OperationRecord с общим идентификатором, отдельным grant и детальной диагностикой. Требуется последующий этап интеграции.
- Переносимый app backup исключает raw ресурсы, values env, trust и pins; не является полным fidelity backup. Отдельный recovery-файл содержит исходные ключи и требует локальной защиты. Сеансовые env действуют только на задачи, не на все CLI.
- Существующие UI макеты сохранены там, где это возможно. Не проверена пиксельная реализация прототипов на всех DPI. Нельзя считать обязательные/желательные требования принятыми без тестов.
- Текущая сборка **не завершённый релиз по ТЗ**. Состояние требований со статусом Ч требует дальнейшей реализации; все остальные требуют проверки.
