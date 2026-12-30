//! Каталог, обнаружение, управление пакетами и проверка версий инструментов.
pub(crate) mod catalog;
mod detection;
mod packages;
mod versions;
pub(crate) mod ui;
mod providers;
mod passport;
mod diagnostics;
mod management;
mod presentation;
