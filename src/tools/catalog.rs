//! Встроенный каталог. Идентификаторы пакетов заданы явно (не поиск по имени).
use crate::path::{plain_name, tool_key};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Package {
    pub title: &'static str,
    pub id: &'static str,
}

#[derive(Clone, Copy)]
pub(crate) struct Spec {
    pub name: &'static str,
    pub command: &'static str,
    pub category: &'static str,
    pub description: &'static str,
    pub args: &'static str,
    pub packages: &'static [Package],
    pub note: &'static str,
}

const WINLIBS: Package = Package { title: "WinLibs GCC (UCRT)", id: "BrechtSanders.WinLibs.POSIX.UCRT" };
const MSYS2: Package = Package { title: "MSYS2", id: "MSYS2.MSYS2" };
const LLVM: Package = Package { title: "LLVM", id: "LLVM.LLVM" };
const RUSTUP: Package = Package { title: "Rustup", id: "Rustlang.Rustup" };
const PYTHON: &[Package] = &[
    Package { title: "Python 3.11", id: "Python.Python.3.11" },
    Package { title: "Python 3.12", id: "Python.Python.3.12" },
    Package { title: "Python 3.13", id: "Python.Python.3.13" },
    Package { title: "Python 3.14", id: "Python.Python.3.14" },
];
const NODE: &[Package] = &[
    Package { title: "Node.js LTS", id: "OpenJS.NodeJS.LTS" },
    Package { title: "Node.js Current", id: "OpenJS.NodeJS" },
];
const JDK: &[Package] = &[
    Package { title: "Microsoft OpenJDK 17", id: "Microsoft.OpenJDK.17" },
    Package { title: "Microsoft OpenJDK 21", id: "Microsoft.OpenJDK.21" },
];
const DOTNET: &[Package] = &[
    Package { title: ".NET SDK 8", id: "Microsoft.DotNet.SDK.8" },
    Package { title: ".NET SDK 10", id: "Microsoft.DotNet.SDK.10" },
];

macro_rules! tool {
    ($name:literal, $cmd:literal, $category:literal, $desc:literal,
     $args:literal, $packages:expr, $note:literal) => {
        Spec {
            name: $name, command: $cmd, category: $category, description: $desc,
            args: $args, packages: $packages, note: $note,
        }
    };
}

macro_rules! pkg {
    ($title:literal, $id:literal) => {
        &[Package { title: $title, id: $id }]
    };
}

pub(crate) const CATALOG: &[Spec] = &[
    tool!("GCC", "gcc", "C/C++", "Компилятор C", "--version",
        &[WINLIBS], "WinLibs содержит несколько инструментов; удаление пакета затрагивает весь комплект."),
    tool!("G++", "g++", "C/C++", "Компилятор C++", "--version",
        &[WINLIBS], "Входит в комплект GCC/WinLibs."),
    tool!("Clang", "clang", "C/C++", "Компилятор C/C++", "--version",
        &[LLVM], "Входит в LLVM."),
    tool!("Clang++", "clang++", "C/C++", "Компилятор C++", "--version",
        &[LLVM], "Входит в LLVM."),
    tool!("clang-format", "clang-format", "C/C++", "Форматирование кода", "--version", &[LLVM], "Входит в LLVM."),
    tool!("clang-tidy", "clang-tidy", "C/C++", "Статический анализ", "--version", &[LLVM], "Входит в LLVM."),
    tool!("clangd", "clangd", "C/C++", "Языковой сервер", "--version", &[], "Проверьте комплект LLVM."),
    tool!("Doxygen", "doxygen", "Документация", "Генерация документации", "--version", &[], ""),
    tool!("Graphviz", "dot", "Документация", "Графы", "-V", &[], ""),
    tool!("CTest", "ctest", "Сборка", "Запуск тестов CMake", "--version", &[], "Входит в CMake."),
    tool!("VS Code CLI", "code", "Редакторы", "Профили и расширения", "--version", &[], "Выберите CLI code.cmd или code из доверенного каталога."),
    tool!("MSVC", "cl", "C/C++", "Компилятор Visual C++", "/Bv",
        pkg!("Visual Studio Build Tools 2022", "Microsoft.VisualStudio.2022.BuildTools"),
        "В установщике Visual Studio выберите рабочую нагрузку C++. Для работы может требоваться среда Developer Command Prompt."),
    tool!("GDB", "gdb", "C/C++", "Отладчик", "--version",
        &[WINLIBS], "Входит в комплект WinLibs. Часто устанавливается через MSYS2."),
    tool!("MSYS2", "msys2", "C/C++", "Среда сборки", "--version",
        &[MSYS2], "Установка среды не устанавливает автоматически выбранные пакеты GCC/GDB из pacman."),
    tool!("ARM GNU Toolchain", "arm-none-eabi-gcc", "Embedded", "Компилятор ARM", "--version",
        pkg!("Arm GNU Toolchain", "Arm.GnuArmEmbeddedToolchain"), ""),
    tool!("OpenOCD", "openocd", "Embedded", "Отладчик микроконтроллеров", "--version",
        pkg!("xPack OpenOCD", "xpack-dev-tools.openocd-xpack"), ""),
    tool!("PlatformIO", "pio", "Embedded", "Сборка embedded-проектов", "--version",
        &[], "PlatformIO Core устанавливается средствами Python (например, uv tool install platformio). Добавьте каталог установленного pio в PATH профиля."),
    tool!("Rust", "rustc", "Rust", "Компилятор Rust", "--version",
        &[RUSTUP], "Версия пакета WinGet относится к Rustup, не к rustc. Установленными toolchain можно пользоваться через отдельные исполняемые файлы."),
    tool!("Cargo", "cargo", "Rust", "Система сборки Rust", "--version",
        &[RUSTUP], "Устанавливается с toolchain Rust. Версия Rustup и Cargo различается."),
    tool!("Rustup", "rustup", "Rust", "Менеджер toolchain", "--version",
        &[RUSTUP], "Для просмотра установленных toolchain используйте аргументы toolchain и list (каждый на отдельной строке)."),
    tool!("Python", "python", "Python", "Интерпретатор Python", "--version",
        PYTHON, "Разные ветки Python могут сосуществовать. Закрепите конкретный python.exe за профилем."),
    tool!("pip", "pip", "Python", "Менеджер пакетов Python", "--version",
        PYTHON, "pip поставляется с Python; версия пакета Python не является версией pip."),
    tool!("uv", "uv", "Python", "Менеджер проектов Python", "--version",
        pkg!("uv", "astral-sh.uv"), ""),
    tool!("Node.js", "node", "Web", "Среда JavaScript", "--version",
        NODE, "Инсталляторы Node.js могут заменять предыдущую версию. Для независимых версий используйте разные каталоги (например, nvm-windows)."),
    tool!("npm", "npm", "Web", "Менеджер пакетов Node.js", "--version",
        NODE, "Устанавливается с Node.js, часто доступен как npm.cmd."),
    tool!("Bun", "bun", "Web", "Среда JavaScript", "--version",
        pkg!("Bun", "Oven-sh.Bun"), ""),
    tool!("pnpm", "pnpm", "Web", "Менеджер пакетов Node.js", "--version",
        pkg!("pnpm", "pnpm.pnpm"), ""),
    tool!("Java", "java", "Java", "Виртуальная машина Java", "-version",
        JDK, "Разные JDK могут сосуществовать; при необходимости задайте JAVA_HOME в профиле."),
    tool!("javac", "javac", "Java", "Компилятор Java", "-version",
        JDK, "Входит в JDK."),
    tool!("Maven", "mvn", "Java", "Система сборки Java", "--version",
        &[], "Установите Maven штатным способом и зарегистрируйте mvn.cmd; отдельный пакет в каталоге WinGet не задан."),
    tool!("Gradle", "gradle", "Java", "Система сборки Java", "--version",
        &[], "Установите Gradle штатным способом или используйте Gradle Wrapper проекта. Можно зарегистрировать gradle.bat."),
    tool!(".NET SDK", "dotnet", ".NET", "Среда .NET", "--list-sdks",
        DOTNET, "Один dotnet.exe может использовать несколько SDK. Пин файла не заменяет выбор версии SDK в global.json."),
    tool!("Go", "go", "Go", "Компилятор и инструменты Go", "version",
        pkg!("Go", "GoLang.Go"), ""),
    tool!("CMake", "cmake", "Сборка", "Генератор сборки", "--version",
        pkg!("CMake", "Kitware.CMake"), ""),
    tool!("Ninja", "ninja", "Сборка", "Система сборки", "--version",
        pkg!("Ninja", "Ninja-build.Ninja"), ""),
    tool!("Make", "make", "Сборка", "Система сборки", "--version",
        &[], "В MSYS2 устанавливается через pacman. Бинарник можно добавить вручную."),
    tool!("Git", "git", "Контроль версий", "Система контроля версий", "--version",
        pkg!("Git", "Git.Git"), ""),
    tool!("GitHub CLI", "gh", "Контроль версий", "Клиент GitHub", "--version",
        pkg!("GitHub CLI", "GitHub.cli"), ""),
    tool!("Docker", "docker", "DevOps", "Контейнеры", "--version",
        pkg!("Docker Desktop", "Docker.DockerDesktop"), "Для запуска контейнеров нужны соответствующие службы и, возможно, WSL2."),
    tool!("kubectl", "kubectl", "DevOps", "Клиент Kubernetes", "version\n--client",
        pkg!("kubectl", "Kubernetes.kubectl"), ""),
    tool!("Terraform", "terraform", "DevOps", "Управление инфраструктурой", "version",
        pkg!("Terraform", "Hashicorp.Terraform"), ""),
    tool!("Pacman", "pacman", "C/C++", "Менеджер пакетов MSYS2", "--version", &[MSYS2], "Используйте pacman.exe из MSYS2/usr/bin."),
    tool!("Scoop", "scoop", "Менеджеры пакетов", "Менеджер инструментов Windows", "--version", &[], "Требуется уже установленный Scoop."),
    tool!("Clippy", "cargo-clippy", "Rust", "Линтер Rust", "--version", &[], "Компонент выбранного Rust toolchain."),
    tool!("Rustfmt", "rustfmt", "Rust", "Форматирование Rust", "--version", &[], ""),
    tool!("Ruff", "ruff", "Python", "Линтер и форматирование Python", "--version", &[], ""),
    tool!("Pytest", "pytest", "Python", "Тестирование Python", "--version", &[], ""),
    tool!("TypeScript", "tsc", "Web", "Компилятор TypeScript", "--version", &[], ""),
    tool!("ESLint", "eslint", "Web", "Линтер JavaScript", "--version", &[], ""),
    tool!("vcpkg", "vcpkg", "C/C++", "Зависимости C/C++", "version", &[], "Установка зависимостей из vcpkg.json проекта."),
    tool!("Conan", "conan", "C/C++", "Зависимости C/C++", "--version", &[], "Conan 2: установка зависимостей из conanfile.py/txt."),
    tool!("ARM GDB", "arm-none-eabi-gdb", "Embedded", "Отладчик ARM", "--version",
        pkg!("Arm GNU Toolchain", "Arm.GnuArmEmbeddedToolchain"), ""),

];

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Item {
    pub name: String,
    pub command: String,
    pub category: &'static str,
    pub description: &'static str,
    pub args: String,
    pub packages: &'static [Package],
    pub note: &'static str,
}

impl Item {
    pub fn key(&self) -> String {
        tool_key(&self.command)
    }
}

pub(crate) fn items(custom: &str) -> Vec<Item> {
    let mut items: Vec<_> = CATALOG.iter().map(|spec| Item {
        name: spec.name.into(),
        command: spec.command.into(),
        category: spec.category,
        description: spec.description,
        args: spec.args.into(),
        packages: spec.packages,
        note: spec.note,
    }).collect();
    let mut seen: HashSet<_> = items.iter().map(Item::key).collect();
    items.extend(custom.lines().map(str::trim)
        .filter(|name| plain_name(name) || std::path::Path::new(name).is_absolute())
        .filter(|name| seen.insert(tool_key(name)))
        .map(|name| Item {
            name: name.into(),
            command: name.into(),
            category: "Свои инструменты",
            description: "Пользовательский инструмент",
            args: "--version".into(),
            packages: &[],
            note: "Пакет не связан с каталогом WinGet. Укажите файл или добавьте каталог в PATH профиля.",
        }));
    items
}

pub(crate) fn description_for_filename(name: &str) -> Option<&'static str> {
    let base = if cfg!(windows) { std::path::Path::new(name).file_stem()?.to_str()? } else { name };
    CATALOG.iter().find(|spec| {
        if cfg!(windows) {
            spec.command.eq_ignore_ascii_case(base)
        } else {
            spec.command == name
        }
    }).map(|spec| spec.description)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_commands_do_not_duplicate_catalog() {
        let items = items("git\ncustom-tool\ncustom-tool\n../invalid");
        assert_eq!(items.iter().filter(|item| item.command == "git").count(), 1);
        assert_eq!(items.iter().filter(|item| item.command == "custom-tool").count(), 1);
        assert!(!items.iter().any(|item| item.command == "../invalid"));
    }
}
