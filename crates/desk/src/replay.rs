//! Optional regression with local, anonymized reference results. The fixture
//! stores ordinal session numbers, milliseconds, flags and expected labels only.
use super::*;
use std::fs;
#[test]
#[ignore = "requires a local replay directory with labels, signals and event times"]
fn replay_reference() -> anyhow::Result<()> {
    let root = std::path::PathBuf::from(std::env::var("TRELLIS_REPLAY_DIR")?);
    let read = |name: &str| -> anyhow::Result<Value> {
        Ok(serde_json::from_slice(&fs::read(root.join(name))?)?)
    };
    let plan = read("compare-rust.json")?;
    let times = read("event-times.json")?;
    let start = plan["start"].as_i64().unwrap();
    let end = plan["end"].as_i64().unwrap();
    let mut data = json!({"sessions":[],"work_signals":{}});
    for line in fs::read_to_string(root.join("rust-live.log"))?
        .lines()
        .filter_map(|x| x.strip_prefix("REPLAY "))
    {
        let row: Value = serde_json::from_str(line)?;
        let i = items(&data["sessions"]).len();
        assert_eq!(row["index"], i);
        let id = i.to_string();
        let group = &plan["folders"][i];
        assert!(group.is_number());
        data["sessions"].as_array_mut().unwrap().push(
            json!({"id":id,"agent":"codex","workspace":format!("E:/workspace/client-{group}")}),
        );
        data["work_signals"][&id] = json!(items(&row["live"])
            .iter()
            .filter(|e| e["at"].as_i64().is_some_and(|t| t <= end))
            .collect::<Vec<_>>());
    }
    assert_eq!(
        items(&plan["folders"]).len(),
        items(&data["sessions"]).len()
    );
    let report = analyze(&data, end);
    let matching = |x: &Value| {
        report.rounds.iter().find(|r| {
            x[0] == r.session
                && r.requests
                    .iter()
                    .any(|t| t.abs_diff(x[1].as_i64().unwrap()) < 3000)
        })
    };
    let anchors = items(&plan["anchors"]);
    let covered = anchors.iter().filter(|x| matching(x).is_some()).count();
    let (mut classified, mut verified, mut gaps, mut carried, mut different, mut errors) =
        (0, 0, 0, 0, 0, 0);
    let cases = items(&plan["cases"]);
    for x in cases {
        let Some(r) = matching(x) else {
            different += 1;
            continue;
        };
        let kind = if r.hold
            || r.limited
            || matches!(r.status.as_str(), "interrupted" | "failed" | "superseded")
        {
            ""
        } else {
            match r.intent {
                "release" => "发布",
                "upgrade" => "升级",
                _ => "",
            }
        };
        if x[2] != kind {
            errors += 1
        }
        if x[3] != kind
            || x[4] != r.verified()
            || x[5] != r.status
            || x[6] != r.gate
            || x[7] != r.carried.join("+")
            || x[8] != r.requests.len()
        {
            different += 1
        }
        classified += usize::from(!kind.is_empty());
        verified += usize::from(r.verified());
        gaps += usize::from(!r.gaps().is_empty());
        carried += usize::from(!r.carried.is_empty());
    }
    let (mut quiet, mut attention, mut clear) = (0, 0, 0);
    for (i, seq) in items(&times).iter().enumerate() {
        let events = items(&data["work_signals"][i.to_string()]);
        for window in items(seq).windows(2) {
            let (at, next) = (window[0].as_i64().unwrap(), window[1].as_i64().unwrap());
            if next - at < 600000 || !(start..=end).contains(&(at + 600000)) {
                continue;
            }
            if events
                .iter()
                .rev()
                .find(|e| e["at"].as_i64().unwrap() <= at)
                .is_some_and(|e| {
                    matches!(
                        text(&e["kind"]),
                        "interrupted" | "end" | "failed" | "waiting"
                    )
                })
            {
                continue;
            }
            let watch = |now, updated| {
                let mut rows = vec![];
                let past: Vec<_> = events
                    .iter()
                    .filter(|e| e["at"].as_i64().unwrap() <= now)
                    .cloned()
                    .collect();
                split(i, &past, now, &mut rows);
                rows.last().and_then(|r| r.watch("active", updated, now))
            };
            if watch(at + 600000, at).is_some() {
                quiet += 1;
                attention += usize::from(
                    next > at + 900000 && watch(at + 900000, at) == Some(Watch::Attention),
                );
                clear += usize::from(watch(next, next).is_none());
            }
        }
    }
    println!("anchors={covered}/{} cases={} classified={classified} label_errors={errors} parity_diffs={different} verified={verified} gaps={gaps} carried={carried} quiet={quiet} attention={attention} clear={clear}",anchors.len(),cases.len());
    assert!(!cases.is_empty() && !anchors.is_empty());
    assert_eq!(different, 0);
    assert_eq!(covered, anchors.len());
    Ok(())
}
