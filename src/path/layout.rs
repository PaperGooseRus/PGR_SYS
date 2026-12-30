//! Общая компоновка редакторов PATH.
use eframe::egui;

const ACTION_WIDTH: f32 = 208.0;
const ACTION_HEIGHT: f32 = 30.0;
#[cfg(windows)]
const LIST_PADDING: f32 = 6.0;

pub(crate) fn child(ui: &mut egui::Ui, id: &'static str, rect: egui::Rect) -> egui::Ui {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child
}

/// Область списков и общая панель действий занимают всю оставшуюся высоту.
pub(crate) fn editor_columns(ui: &mut egui::Ui) -> (egui::Ui, egui::Ui) {
    let size = ui.available_size().max(egui::Vec2::ZERO);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let gap = ui.spacing().item_spacing.x;
    let action_width = ACTION_WIDTH.min((rect.width() - gap).max(0.0) * 0.45);
    let list_right = (rect.right() - action_width - gap).max(rect.left());

    let lists = egui::Rect::from_min_max(
        rect.min,
        egui::pos2(list_right, rect.bottom()),
    );
    let actions = egui::Rect::from_min_max(
        egui::pos2((list_right + gap).min(rect.right()), rect.top()),
        rect.max,
    );

    (child(ui, "lists", lists), child(ui, "actions", actions))
}

/// Две равные смежные панели без промежутка между внешними границами.
#[cfg(windows)]
pub(crate) fn touching_lists(ui: &mut egui::Ui) -> (egui::Ui, egui::Ui) {
    let size = ui.available_size().max(egui::Vec2::ZERO);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let middle = rect.center().x;
    let left = egui::Rect::from_min_max(rect.min, egui::pos2(middle, rect.bottom()));
    let right = egui::Rect::from_min_max(egui::pos2(middle, rect.top()), rect.max);

    ui.painter().rect_filled(rect, 0.0, ui.visuals().faint_bg_color);
    ui.painter().line_segment(
        [egui::pos2(middle, rect.top()), egui::pos2(middle, rect.bottom())],
        ui.visuals().widgets.noninteractive.bg_stroke,
    );

    let padding = LIST_PADDING.min((left.width().min(left.height()) / 2.0).max(0.0));
    (
        child(ui, "system", left.shrink(padding)),
        child(ui, "user", right.shrink(padding)),
    )
}

/// Кнопки редакторов имеют одинаковую высоту и всю ширину панели действий.
pub(crate) fn action_button(
    ui: &mut egui::Ui,
    enabled: bool,
    text: &str,
) -> egui::Response {
    let width = ui.available_width();
    ui.add_enabled(
        enabled,
        egui::Button::new(text)
            .truncate()
            .min_size(egui::vec2(width, ACTION_HEIGHT)),
    )
}


/// Верхний редактор и поле предпросмотра ниже него, с независимой прокруткой.
pub(crate) fn editor_with_preview(ui: &mut egui::Ui) -> (egui::Ui, egui::Ui) {
    let size = ui.available_size().max(egui::Vec2::ZERO);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let gap = ui.spacing().item_spacing.y;
    let usable = (rect.height() - gap).max(0.0);
    let divider = rect.top() + usable * 0.64;
    let editor = egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), divider));
    let preview = egui::Rect::from_min_max(
        egui::pos2(rect.left(), (divider + gap).min(rect.bottom())),
        rect.max,
    );
    ui.painter().line_segment(
        [egui::pos2(rect.left(), divider), egui::pos2(rect.right(), divider)],
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
    (child(ui, "editor", editor), child(ui, "preview", preview))
}
