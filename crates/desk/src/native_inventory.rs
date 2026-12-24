//! Local file groups and explicitly confirmed orders share one selection policy.
use super::*;
use crate::window::work::{Form, Field::{Choice, Line}};
use std::collections::HashMap;

fn source(f: &Value) -> [&str; 4] {
    ["owner", "thread", "project", "group_ref"].map(|k| text(&f[k]))
}
fn dispatchable(files: &[&Value]) -> bool {
    (1..=16).contains(&files.len())
        && files
            .iter()
            .all(|f| f["dispatchable"] == true && source(f) == source(files[0]))
}
fn file_order(
    view: &Value,
    files: &[&Value],
    purpose: Option<&str>,
    caption: &str,
) -> Confirmation {
    if !dispatchable(files)
        || purpose.is_some()
            && files.iter().any(|f| {
                !f["document"]["revision"].is_string()
                    || purpose != Some("trace") && f["document"]["guard"] != ""
            })
    {
        return None;
    }
    let picks: Vec<_> = files
        .iter()
        .map(|f| crate::artifacts::file_pick(f))
        .collect();
    let mut p = json!({"files":picks,"checked_at":view["checked_at"]});
    if let Some(op) = purpose {
        p["purpose"] = json!(op);
    }
    let names = files
        .iter()
        .map(|f| text(&f["name"]))
        .collect::<Vec<_>>()
        .join("\n");
    Some((format!("向 {} 派单 · {caption} · 共 {} 个文件\n{names}\n由原端核对用途和依赖，Trellis 不会直接删除文件。",text(&files[0]["owner"]),files.len()),("artifact-dispatch",p)))
}

pub(in crate::window) fn selection_actions(
    ui: &mut Ui,
    view: &Value,
    selected: &[Value],
    confirm: &mut Confirmation,
    send: &mut Option<Action>,
) {
    if selected.is_empty() {
        return;
    }
    let files = items(&view["items"])
        .iter()
        .filter(|f| {
            selected.iter().any(|p| {
                p["id"] == f["id"]
                    && p["stamp"] == f["stamp"]
                    && p["revision"] == f["document"]["revision"]
            })
        })
        .collect::<Vec<_>>();
    if files.len() != selected.len() {
        ui.label("所选文件已变化，请重新盘点");
        return;
    }
    let docs = files.iter().all(|f| f["document"]["revision"].is_string());
    let (compare, differences) = crate::artifacts::comparison_options(&files);
    if docs && compare && ui.button("比对版本").clicked() {
        *send = Some(("artifact-compare", json!({"files":selected})));
    }
    if docs && differences && ui.button("查看差异").clicked() {
        *send = Some(("artifact-diff", json!({"files":selected})));
    }
    if docs && selected.len() > 1 && !compare {
        meta(ui, &["比对需要 2 至 32 份格式相同且信息完整的文档"]);
    }
    if !dispatchable(&files) {
        meta(ui, &["派单需选择同一来源、可发送的 1 至 16 个文件"]);
        return;
    }
    if !docs {
        if ui.button("派回原端核查").clicked() {
            *confirm = file_order(view, &files, None, "核查产物");
        }
        return;
    }
    for (op, name) in [
        ("trace", "查明用途"),
        ("archive", "整理归档"),
        ("discard", "申请删除"),
    ] {
        if op != "trace" && files.iter().any(|f| f["document"]["guard"] != "") {
            continue;
        }
        if ui.button(name).clicked() {
            *confirm = file_order(view, &files, Some(op), name);
        }
    }
}

fn file_label(f: &Value) -> &'static str {
    match text(&f["policy"]) {
        "candidate" => "可清理候选",
        "keep" => "需保留",
        _ => "用途待核实",
    }
}

pub(in crate::window) fn location_actions(ui:&mut Ui,f:&Value,form:&mut Option<Form>,send:&mut Option<Action>) {
    if !f["receipt"].is_string() { return; }
    if f["exists"] == false {
        ui.label("旧交付收据（原路径不可核实）");
        if ui.small_button("重新定位").clicked() {
            *form=Some(Form::new("定位交付文件","artifact-locate-preview",
                json!({"id":f["id"],"receipt":f["receipt"],"mode":"file"}),
                vec![Choice("mode","范围",vec![("file".into(),"指定文件".into()),("directory".into(),"指定目录".into())]),Line("path","本机绝对路径")]));
        }
    } else if f["relocated"] == true {
        ui.label(if f["relocation_verified"] == true { "已确认定位" } else { "人工指定，未核实" });
    } else if f["receipt_can_hash"] == true && f["receipt_fingerprint"] != true {
        if ui.small_button("保存定位指纹").clicked() {
            *send=Some(("artifact-save-proof",json!({"id":f["id"],"receipt":f["receipt"]})));
        }
    }
}
pub(super) fn file_drawers(
    ui: &mut Ui,
    d: &Value,
    view: &Value,
    q: &str,
    limit: &mut usize,
    confirm: &mut Confirmation,
    form: &mut Option<Form>,
    send: &mut Option<Action>,
) {
    let files = items(&view["items"]);
    let mut groups = BTreeMap::<[&str; 4], Vec<&Value>>::new();
    let mut by_id = HashMap::new();
    let titles = items(&d["sessions"])
        .iter()
        .filter(|s| s["desk_thread"].is_string())
        .map(|s| (text(&s["desk_thread"]), text(&s["title"])))
        .collect::<HashMap<_, _>>();
    let title_for = |f: &Value| {
        titles
            .get(text(&f["thread"]))
            .copied()
            .filter(|s| !s.is_empty())
            .unwrap_or_default()
    };
    for f in files {
        by_id.insert(text(&f["id"]), f);
        if match_query(
            q,
            &[
                text(&f["name"]),
                text(&f["path"]),
                text(&f["owner"]),
                text(&f["project"]),
                title_for(f),
                file_label(f),
            ],
        ) {
            groups.entry(source(f)).or_default().push(f);
        }
    }
    let compared = &view["compared"];
    let sets = items(&compared["sets"])
        .iter()
        .map(|set| {
            items(set)
                .iter()
                .filter_map(|id| by_id.get(text(id)).copied())
                .collect::<Vec<_>>()
        })
        .filter(|g| {
            g.len() >= 2
                && g.iter()
                    .any(|f| groups.contains_key(&source(f)) && groups[&source(f)].contains(f))
        })
        .collect::<Vec<_>>();
    let count = groups
        .values()
        .flatten()
        .filter(|f| f["candidate"] == true)
        .count();
    let size = groups
        .values()
        .flatten()
        .filter(|f| f["candidate"] == true)
        .filter_map(|f| f["size"].as_u64())
        .sum::<u64>();
    card(ui, |ui| {
        title(ui, &format!("文件候选 · {count} 份"));
        meta(ui, &[&format!("{} 个来源", groups.len()), &file_size(size), "默认保留，核查后再处理"]);
        if view["truncated"] == true || !items(&view["partial"]).is_empty() {
            ui.colored_label(
                colors(ui).warn,
                "本轮仅覆盖部分来源，待核实项不会自动清理。",
            );
        }
        if compared["skipped"].as_u64().unwrap_or(0) > 0 {
            meta(
                ui,
                &[&format!("有 {} 份文档未完成比对", compared["skipped"])],
            );
        }
    });
    if !sets.is_empty() {
    card(ui, |ui| {
        title(ui, &format!("内容相同 · {} 组", sets.len()));
        for (n, set) in sets.iter().enumerate() {
            ui.push_id(("same", text(&set[0]["id"])), |ui| {
                ui.collapsing(
                    format!(
                        "相同内容 {} · {} 份 · 每份 {}",
                        n + 1,
                        set.len(),
                        file_size(set[0]["size"].as_u64().unwrap_or_default())
                    ),
                    |ui| {
                        meta(ui, &["已逐字节计算并比对摘要，仍需核对不同位置的用途。"]);
                        for f in set {
                            ui.push_id(text(&f["id"]), |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(text(&f["path"]));
                                    if !dispatchable(set)
                                        && f["dispatchable"] == true
                                        && ui.small_button("核查该位置").clicked()
                                    {
                                        *confirm =
                                            file_order(view, &[f], Some("trace"), "查明用途");
                                    }
                                });
                            });
                        }
                        if dispatchable(set) && ui.button("派回原端查明用途").clicked() {
                            *confirm = file_order(view, set, Some("trace"), "查明用途");
                        }
                    },
                )
            });
        }
    });
    }
    let mut groups = groups.into_iter().collect::<Vec<_>>();
    groups.sort_by_key(|(_, files)| {
        std::cmp::Reverse(files.iter().filter(|f| f["candidate"] == true).count())
    });
    if groups.is_empty() {
        return;
    }
    records(ui, |ui| {
        for (i, (key, files)) in groups.iter().take((*limit).max(8)).enumerate() {
            if i > 0 {
                divider(ui);
            }
            let [agent, thread, project, reference] = *key;
            let caption = title_for(files[0]);
            let suffix = reference.chars().rev().take(8).collect::<Vec<_>>().into_iter().rev().collect::<String>();
            let fallback = if suffix.is_empty() { "其他本机产物".to_owned() } else { format!("其他本机产物 · {suffix}") };
            let name = if !caption.is_empty() {
                caption
            } else if !project.is_empty() {
                project
            } else {
                &fallback
            };
            let n = files.iter().filter(|f| f["candidate"] == true).count();
            let candidates = files
                .iter()
                .copied()
                .filter(|f| f["candidate"] == true && f["dispatchable"] == true)
                .collect::<Vec<_>>();
            let state = if n > 0 {
                format!("{n} 份候选")
            } else {
                String::new()
            };
            ui.push_id(("file-group",key),|ui|{
                record(ui,if agent.is_empty(){Mark::Symbol(Glyph::Files)}else{Mark::Client(agent)},name,
                    &joined(&[client_name(&d["hub"],agent),&format!("{} 个文件",files.len()),if project==name{""}else{project},if thread.is_empty(){"按来源合并"}else{"同一会话"}]),
                    "",&state,|ui|{
                        for (part,batch) in candidates.chunks(16).enumerate(){
                            ui.push_id(part,|ui|{
                                if ui.button(format!("派回原端核查 {} 个候选",batch.len())).clicked(){*confirm=file_order(view,batch,None,"核查清理候选");}
                            });
                        }
                        for f in files{
                            ui.push_id(text(&f["id"]),|ui|{
                                ui.horizontal_wrapped(|ui|{
                                    ui.label(strong(ui,text(&f["name"]),14.));
                                    meta(ui,&[file_label(f),&file_size(f["size"].as_u64().unwrap_or_default())]);
                                    if f["exists"] == true && f["relocated"] != true && ui.small_button(if f["kept"]==true{"取消保留"}else{"标为保留"}).clicked(){
                                        *send=Some(("artifact-keep",json!({"id":f["id"],"stamp":f["stamp"],"expected":f["kept"]})));
                                    }
                                    location_actions(ui,f,form,send);
                                    if f["dispatchable"]==true && ui.small_button("核查用途").clicked(){
                                        let op=f["document"]["revision"].is_string().then_some("trace");
                                        *confirm=file_order(view,&[f],op,"核查用途");
                                    }
                                });
                                meta(ui,&[text(&f["assessment"]),text(&f["path"])]);
                            });
                        }
                    });
            });
        }
    });
    if groups.len() > (*limit).max(8) && ui.button("显示更多来源").clicked() {
        *limit = (*limit).max(8) + 20;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordinary_files_never_get_a_document_order_or_disclose_a_path() {
        let v = json!({"checked_at":"2026-12-01T12:00:00Z"});
        let mut f = json!({"id":"one","name":"out.tmp","stamp":"one","thread":"a","group_ref":"x","owner":"codex","project":"p","dispatchable":true,"path":"private/path/out.tmp"});
        assert!(file_order(&v, &[&f], Some("archive"), "归档").is_none());
        let (msg, (op, p)) = file_order(&v, &[&f], None, "核查").unwrap();
        assert_eq!(op, "artifact-dispatch");
        assert!(!msg.contains("private/path") && !p.to_string().contains("private/path"));
        assert!(p.get("purpose").is_none());
        let mut g = f.clone();
        g["thread"] = json!("b");
        assert!(!dispatchable(&[&f, &g]));
        f["document"] = json!({"revision":"v","guard":"protected"});
        assert!(file_order(&v, &[&f], Some("discard"), "删除").is_none());
        assert!(file_order(&v, &[&f], Some("trace"), "核查").is_some());
        f["dispatchable"] = json!(false);
        assert!(file_order(&v, &[&f], None, "核查").is_none());
    }
}
