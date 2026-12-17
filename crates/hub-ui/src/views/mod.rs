pub mod agents;
pub mod assistant;
pub mod dashboard;
pub mod handoff;
pub mod markdown;
pub mod memory;
pub mod settings;
pub mod tasks;

use crate::theme::{display, MUTED};
use crate::widgets;
use eframe::egui::{RichText, Ui};

pub fn page_heading(ui: &mut Ui, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).font(display(30.0)).color(crate::theme::INK));
    ui.add_space(4.0);
    widgets::label_wrapped(ui, subtitle, 13.0, MUTED);
}
