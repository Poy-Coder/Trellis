//! Native update dialog launcher.
use super::*;
pub(super) fn update_button(ui: &mut Ui) -> bool {
    primary(ui, "检查更新", Some(Glyph::Refresh))
}
