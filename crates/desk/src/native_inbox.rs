//! Review suggestions without rendering the underlying MCP payload.
use super::*;
use crate::inbox::{detail, supplement};

pub(in crate::window) fn card_text(entry: &Value) -> (&str, &str) {
    let title = text(&entry["title"]).trim();
    let summary = text(&entry["summary"]).trim();
    // Untitled submissions get a title synthesized from the first 28 characters.
    if title.is_empty()
        || title
            .strip_suffix('…')
            .is_some_and(|s| s.chars().count() == 28 && summary.starts_with(s))
    {
        (summary, "")
    } else if title == summary || summary == "来自 Agent 的新任务建议" {
        (title, "")
    } else {
        (title, summary)
    }
}

impl Screen {
    pub(super) fn inbox(&mut self, ui: &mut Ui, hub: &Value, q: &str) {
        let entries: Vec<_> = items(&hub["inbox"])
            .iter()
            .filter(|e| e["status"] == "pending")
            .filter(|entry| {
                let (heading, summary) = card_text(entry);
                match_query(q, &[heading, summary])
            })
            .collect();
        section(ui, Glyph::Tray, "待处理建议", Some(entries.len()), |_| {});
        if entries.is_empty() {
            card(ui, |ui| {
                empty(
                    ui,
                    Glyph::Check,
                    if q.is_empty() {
                        "收件箱已清空"
                    } else {
                        "未找到匹配建议"
                    },
                )
            });
        }
        for entry in entries {
            let (heading, summary) = card_text(entry);
            ui.push_id(("inbox", text(&entry["id"])), |ui| {
                card(ui, |ui| {
                    let c = colors(ui);
                    let agent = text(&entry["agent_id"]);
                    if !agent.is_empty() {
                        let row = ui.allocate_space(egui::vec2(ui.available_width(), 23.)).1;
                        logo(ui, row.left_center() + egui::vec2(11., 0.), 21., agent);
                        line(
                            ui,
                            row.left_center() + egui::vec2(31., 0.),
                            row.width() - 124.,
                            client_name(hub, agent),
                            regular(12.5),
                            c.muted,
                        );
                        right(
                            ui,
                            row.right_center(),
                            &ago(&entry["created_at"]),
                            regular(12.),
                            c.muted,
                        );
                    }
                    title(ui, heading);
                    if !summary.is_empty() {
                        ui.colored_label(c.body, summary);
                    }
                    let data = detail(text(&entry["detail"]));
                    let lines = supplement(&data, heading, summary);
                    let refs = items(&entry["evidence"]);
                    let key = ui.scope_id().with("details");
                    let mut open = ui.data(|d| d.get_temp::<bool>(key).unwrap_or(false));
                    ui.horizontal(|ui| {
                        let accept = match text(&entry["kind"]) {
                            "proposal" => "采纳为任务",
                            "memory" => "存为记忆",
                            _ => "采纳",
                        };
                        if link_button(ui, accept) {
                            self.accept_suggestion(hub, entry, &data, heading, accept);
                        }
                        if ui
                            .add(
                                egui::Button::new(RichText::new("不采纳").color(c.muted))
                                    .frame(false),
                            )
                            .clicked()
                        {
                            self.confirm = Some((
                                format!("不采纳「{heading}」"),
                                ("resolve", json!({"id":entry["id"],"accepted":false})),
                            ));
                        }
                        if !lines.is_empty() || !refs.is_empty() {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.link(if open { "收起" } else { "详情" }).clicked() {
                                        open = !open;
                                        ui.data_mut(|d| d.insert_temp(key, open));
                                    }
                                },
                            );
                        }
                    });
                    if open {
                        inset(ui, |ui| {
                            for line in lines {
                                ui.label(line);
                            }
                            for reference in refs {
                                meta(ui, &[text(reference)]);
                            }
                        });
                    }
                });
            });
        }
    }

    fn accept_suggestion(
        &mut self,
        hub: &Value,
        entry: &Value,
        data: &Value,
        heading: &str,
        accept: &str,
    ) {
        let mut p = json!({"id":entry["id"],"accepted":true});
        let mut prompt = format!("{accept}「{heading}」");
        if entry["kind"] == "proposal" {
            // Hub honors a valid project hint before any fallback selected here.
            let projects = items(&hub["projects"]);
            let fixed = projects
                .iter()
                .find(|project| project["id"] == data["project_id"]);
            if let Some(project) =
                fixed.or_else(|| projects.first().filter(|_| projects.len() == 1))
            {
                prompt = format!("在「{}」创建任务「{heading}」", text(&project["name"]));
                p["project_id"] = project["id"].clone();
            } else if projects.is_empty() {
                self.messages.info("请先新建项目");
                return;
            } else {
                self.edit(Form::new(
                    format!("创建任务「{heading}」"),
                    "resolve",
                    p,
                    vec![Choice(
                        "project_id",
                        "项目",
                        options(&hub["projects"], "name"),
                    )],
                ));
                return;
            }
        }
        self.confirm = Some((prompt, ("resolve", p)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_titles_are_shown_once() {
        let short = json!({"title":"核对清单","summary":"核对清单"});
        assert_eq!(card_text(&short), ("核对清单", ""));
        let summary = "这是一个自动生成标题的较长记忆正文，页面只需完整展示一次。";
        let auto = json!({"title":format!("{}…",summary.chars().take(28).collect::<String>()),"summary":summary});
        assert_eq!(card_text(&auto), (summary, ""));
    }

    #[test]
    fn choose_a_project_only_for_an_unassigned_task_with_multiple_destinations() {
        let mut s = Screen::default();
        let mut h = json!({"projects":[{"id":"a","name":"甲"},{"id":"b","name":"乙"}]});
        let task = json!({"kind":"proposal","id":"one"});
        let stale = json!({"project_id":"removed"});
        s.accept_suggestion(&h, &task, &stale, "核对清单", "采纳为任务");
        assert!(s.confirm.is_none());
        let form = s.tools.form.take().unwrap();
        assert!(matches!(&form.fields[..], [Choice("project_id", _, list)] if list.len() == 2));
        h["projects"].as_array_mut().unwrap().pop();
        s.accept_suggestion(&h, &task, &stale, "核对清单", "采纳为任务");
        assert!(s.tools.form.is_none());
        assert_eq!(
            s.confirm.unwrap().1,
            (
                "resolve",
                json!({"id":"one","accepted":true,"project_id":"a"})
            )
        );
    }
}
