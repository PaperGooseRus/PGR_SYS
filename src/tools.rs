//! Каталог, обнаружение, управление пакетами и проверка версий инструментов.
pub(crate) mod catalog;
pub(crate) mod detection;
pub(crate) mod packages;
mod versions;
pub(crate) mod ui;
mod providers;
pub(crate) mod passport;
pub(crate) mod diagnostics;
mod management;
mod presentation;
