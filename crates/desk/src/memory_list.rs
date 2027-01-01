//! Keep selection by source, not row number. Recompute search results only
//! when the Vault view or query changes. Inspect references lazily for visible
//! documents and bound the amount of Markdown laid out in a single frame.
use super::*;
use sha2::{Digest, Sha256};
use std::sync::{OnceLock, Weak};

const PAGE: usize = 160;

#[derive(Default)]
pub(super) struct List {
    source: Weak<Library>,
    filter: [String; 4],
    hits: Vec<Hit>,
}

struct Hit {
    device: usize,
    index: usize,
    key: String,
    marks: OnceLock<Marks>,
    page: Option<usize>,
}

#[derive(Default)]
struct Marks {
    stale: BTreeSet<usize>,
    matches: BTreeSet<usize>,
    pages: Vec<usize>,
}

fn identity(device: &str, m: &vault::Memory) -> String {
    let body = if m.path.is_empty() {
        format!("{:x}", Sha256::digest(m.text.as_bytes()))
    } else {
        String::new()
    };
    json!([device, m.agent, m.session_id, m.project, m.path, body]).to_string()
}

impl Hit {
    fn data<'a>(&self, lib: &'a Library) -> (&'a String, &'a vault::Memory) {
        let (device, batch) = &lib.devices[self.device];
        (device, &batch.memories[self.index])
    }

    fn marks(&self, lib: &Library, q: &str) -> &Marks {
        self.marks.get_or_init(|| {
            let (device, m) = self.data(lib);
            let mut marks = Marks::default();
            let mut offset = 0;
            let terms = q.split_whitespace().collect::<Vec<_>>();
            for (i, raw) in m.text.split_inclusive('\n').enumerate() {
                if i % PAGE == 0 {
                    marks.pages.push(offset);
                }
                offset += raw.len();
                let line = raw.trim_end_matches(['\n', '\r']);
                if !lib.notices.is_empty() && stale(lib, device, m, i, line) {
                    marks.stale.insert(i);
                }
                if !terms.is_empty() {
                    let lower = line.to_lowercase();
                    if terms.iter().any(|word| lower.contains(word)) {
                        marks.matches.insert(i);
                    }
                }
            }
            marks
        })
    }
}

impl List {
    pub(super) fn prepare(&mut self, lib: &Arc<Library>, filter: [&str; 4], current: &mut String) {
        let source = Arc::downgrade(lib);
        if !self.source.ptr_eq(&source) || self.filter.each_ref().map(String::as_str) != filter {
            self.source = source;
            self.filter = filter.map(str::to_owned);
            self.hits.clear();
            let [q, device, agent, project] = filter;
            let terms = q.split_whitespace().collect::<Vec<_>>();
            for (di, (d, b)) in lib.devices.iter().enumerate() {
                if !device.is_empty() && d != device {
                    continue;
                }
                for (index, m) in b.memories.iter().enumerate() {
                    if (!agent.is_empty() && m.agent != agent)
                        || (!project.is_empty() && m.project != project)
                    {
                        continue;
                    }
                    if !terms.is_empty() {
                        let fields = [
                            m.path.as_str(),
                            &m.project,
                            &m.agent,
                            client(&m.agent),
                            lib.labels.get(d).unwrap_or(d),
                            &m.session_id,
                        ]
                        .join("\n")
                        .to_lowercase();
                        let body = OnceLock::new();
                        if !terms.iter().all(|word| {
                            fields.contains(word)
                                || body.get_or_init(|| m.text.to_lowercase()).contains(word)
                        }) {
                            continue;
                        }
                    }
                    self.hits.push(Hit {
                        device: di,
                        index,
                        key: identity(d, m),
                        marks: OnceLock::new(),
                        page: None,
                    });
                }
            }
        }
        if !self.hits.iter().any(|h| h.key == *current) {
            *current = self.hits.first().map(|h| h.key.clone()).unwrap_or_default();
        }
    }

    pub(super) fn catalog(&self, ui: &mut Ui, lib: &Library, current: &str) -> Option<String> {
        let mut chosen = None;
        ui.spacing_mut().item_spacing.y = 4.;
        egui::ScrollArea::vertical()
            .id_salt(("memory-list", &self.filter))
            .auto_shrink([false, false])
            .show_rows(ui, 59., self.hits.len(), |ui, range| {
                for i in range {
                    let hit = &self.hits[i];
                    let (d, s) = hit.data(lib);
                    let warn = !lib.notices.is_empty()
                        && !hit.marks(lib, &self.filter[0]).stale.is_empty();
                    let hint = format!(
                        "{}{} · {}",
                        if warn { "过时引用 · " } else { "" },
                        lib.labels.get(d).unwrap_or(d),
                        client(&s.agent)
                    );
                    let title = s
                        .path
                        .rsplit(['/', '\\'])
                        .next()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("未命名记忆");
                    if row(ui, title, &hint, current == hit.key, warn) {
                        chosen = Some(hit.key.clone());
                    }
                }
            });
        chosen
    }

    pub(super) fn read(&mut self, ui: &mut Ui, lib: &Library, current: &str) {
        let Some(hit) = self.hits.iter_mut().find(|h| h.key == current) else {
            ui.weak("暂无匹配的原生记忆");
            return;
        };
        let (d, m) = hit.data(lib);
        let c = colors(ui);
        ui.label(strong(ui, "原生记忆 · 只读", 20.));
        ui.weak(format!(
            "{} · {} · {}",
            lib.labels.get(d).unwrap_or(d),
            client(&m.agent),
            m.path
        ));
        if m.sources.len() > 1 {
            ui.weak(format!("同一原件 · 来源 {}", m.sources.join(" + ")));
        }
        let marks = hit.marks(lib, &self.filter[0]);
        let mut page = hit
            .page
            .unwrap_or_else(|| marks.matches.first().copied().unwrap_or(0) / PAGE);
        if !marks.matches.is_empty() || marks.pages.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                if !marks.matches.is_empty() {
                    ui.weak(format!("命中 {} 行", marks.matches.len()));
                }
                if marks.pages.len() > 1 {
                    if ui
                        .add_enabled(page > 0, egui::Button::new("上一页"))
                        .clicked()
                    {
                        page = page.saturating_sub(1);
                    }
                    ui.label(format!("{} / {}", page + 1, marks.pages.len()));
                    if ui
                        .add_enabled(page + 1 < marks.pages.len(), egui::Button::new("下一页"))
                        .clicked()
                    {
                        page += 1;
                    }
                }
            });
        }
        ui.separator();
        if let Some(&start) = marks.pages.get(page) {
            for (n, line) in m.text[start..].lines().take(PAGE).enumerate() {
                let index = n + page * PAGE;
                if marks.stale.contains(&index) {
                    ui.label(
                        RichText::new(format!("过时引用  {}  {line}", index + 1))
                            .background_color(c.warn_bg)
                            .color(c.warn),
                    );
                } else if marks.matches.contains(&index) {
                    ui.label(
                        RichText::new(format!("{}  {line}", index + 1))
                            .background_color(c.tint)
                            .color(c.accent),
                    );
                } else {
                    ui.label(line);
                }
            }
        }
        hit.page = Some(page);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inserts_do_not_move_selection_and_search_can_span_fields() {
        let mut lib = Arc::new(Library::default());
        let memo = vault::Memory {
            agent: "codex".to_owned(),
            path: "memo.md".into(),
            project: "海岸".into(),
            text: format!("{}验证通过\n", "说明\r\n".repeat(PAGE)),
            ..Default::default()
        };
        Arc::make_mut(&mut lib).devices.push((
            "home".into(),
            Batch {
                memories: vec![memo.clone()],
                ..Default::default()
            },
        ));
        let mut list = List::default();
        let mut current = String::new();
        list.prepare(&lib, [""; 4], &mut current);
        let selected = current.clone();
        Arc::make_mut(&mut lib).devices[0].1.memories.insert(
            0,
            vault::Memory {
                path: "earlier.md".into(),
                project: "山野".into(),
                text: "another".into(),
                ..memo
            },
        );
        list.prepare(&lib, [""; 4], &mut current);
        assert_eq!(current, selected);
        assert_eq!(list.hits[1].key, selected);
        list.prepare(&lib, ["海岸 验证 codex", "home", "", ""], &mut current);
        assert_eq!(list.hits.len(), 1);
        let hit = &list.hits[0];
        assert_eq!(hit.key, selected);
        let marks = hit.marks(&lib, &list.filter[0]);
        assert_eq!(marks.matches.first(), Some(&PAGE));
        assert_eq!(&hit.data(&lib).1.text[marks.pages[1]..], "验证通过\n");
        list.prepare(&lib, ["", "home", "codex", "海岸"], &mut current);
        assert_eq!(list.hits.len(), 1);
        list.prepare(&lib, [""; 4], &mut current);
        assert_eq!(list.hits.len(), 2);
        list.prepare(&lib, ["", "other", "", ""], &mut current);
        assert!(current.is_empty() && list.hits.is_empty());
    }
}
