//! Общие элементы интерфейса инструментов. Цвет всегда сопровождается подписью.
use crate::tools::versions::ProbeResult;
use eframe::egui::{self, Color32, RichText};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone { Good, Info, Warning, Error, Neutral }

pub(crate) fn color(ui: &egui::Ui, tone: Tone) -> Color32 {
    let dark = ui.visuals().dark_mode;
    match tone {
        Tone::Good => if dark { Color32::from_rgb(123, 211, 156) } else { Color32::from_rgb(22, 112, 58) },
        Tone::Info => if dark { Color32::from_rgb(132, 186, 250) } else { Color32::from_rgb(30, 94, 160) },
        Tone::Warning => if dark { Color32::from_rgb(245, 194, 107) } else { Color32::from_rgb(148, 91, 5) },
        Tone::Error => ui.visuals().error_fg_color,
        Tone::Neutral => ui.visuals().widgets.noninteractive.fg_stroke.color,
    }
}

pub(crate) fn status(ui: &mut egui::Ui, text: &str, tone: Tone) -> egui::Response {
    let mark = match tone {
        Tone::Good => "●", Tone::Info => "◆", Tone::Warning => "▲",
        Tone::Error => "!", Tone::Neutral => "○",
    };
    ui.label(RichText::new(format!("{mark} {text}")).color(color(ui, tone)).small())
}

pub(crate) fn requirement_tone(text: &str, ok: bool) -> Tone {
    if ok { Tone::Good } else if matches!(text, "Отсутствует" | "Ошибка проверки версии" | "Псевдоним или недоступный файл") {
        Tone::Error
    } else if matches!(text, "Не проверен" | "Нужна проверка версии") {
        Tone::Neutral
    } else { Tone::Warning }
}

/// Одинаковая высота и ширина соседних действий; в узких панелях строки переносятся.
pub(crate) fn action(ui: &mut egui::Ui, enabled: bool, label: &str, width: f32) -> egui::Response {
    ui.add_enabled(enabled, egui::Button::new(label).truncate().min_size(egui::vec2(width, 30.0)))
        .on_hover_text(label)
}

/// Показываем лишь однозначный числовой токен из первой строки фактического вывода.
/// Для неоднозначных или нестандартных выводов пользователь видит весь текст во всплывающей подсказке.
pub(crate) fn version_caption(result: Option<&ProbeResult>) -> String {
    let Some(result) = result else { return "Не проверена".into(); };
    let Ok(text) = &result.result else { return "Ошибка".into(); };
    let Some(first) = text.lines().find(|line| !line.trim().is_empty()) else { return "Нет вывода".into(); };
    let mut candidates = first.split(|c: char| !c.is_ascii_alphanumeric() && !".-+_".contains(c))
        .filter_map(|token| {
            let token = token.strip_prefix('v').unwrap_or(token);
            let mut parts = token.split('.');
            let first = parts.next()?;
            let second = parts.next()?;
            if !first.is_empty() && first.chars().all(|c| c.is_ascii_digit())
                && second.chars().next().is_some_and(|c| c.is_ascii_digit())
                && token.len() <= 36 {
                Some(token)
            } else { None }
        }).collect::<Vec<_>>();
    candidates.sort_unstable();
    candidates.dedup();
    if candidates.len() == 1 { candidates[0].to_owned() }
    else { "См. вывод".into() }
}

pub(crate) fn version_label(ui: &mut egui::Ui, result: Option<&ProbeResult>) -> egui::Response {
    let response = ui.label(version_caption(result));
    if let Some(result) = result {
        let text = match &result.result { Ok(text) | Err(text) => text };
        response.on_hover_text(format!("Аргументы: {}\n{}", result.arguments.replace('\n', " "), text))
    } else { response }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn result(text: &str) -> ProbeResult {
        ProbeResult { arguments: "--version".into(), profile_context: true, result: Ok(text.into()) }
    }
    #[test]
    fn version_caption_uses_observed_output() {
        assert_eq!(version_caption(Some(&result("node v20.12.1"))), "20.12.1");
        assert_eq!(version_caption(Some(&result("gcc (GCC) 14.2.0\nCopyright"))), "14.2.0");
        assert_eq!(version_caption(Some(&result("tool 1.2.3 (runtime 2.4.0)"))), "См. вывод");
        assert_eq!(version_caption(None), "Не проверена");
    }
}
