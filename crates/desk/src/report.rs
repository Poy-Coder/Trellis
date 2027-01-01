//! A separate, opaque canvas. Never draw UI screenshots, custom client IDs,
//! device labels, project names or any free-form text from the Vault.
use super::*;
use image::ImageEncoder;
use skrifa::{
    instance::Size,
    outline::{DrawSettings, OutlinePen},
    FontRef, MetadataProvider,
};
use std::{fs, io::Write};
use vello_cpu::{
    color::AlphaColor,
    kurbo::{BezPath, RoundedRect, Shape},
    Pixmap, RenderContext, Resources,
};

struct Pen(BezPath, f32, f32);
impl Pen {
    fn point(&self, x: f32, y: f32) -> (f64, f64) {
        ((self.1 + x) as f64, (self.2 - y) as f64)
    }
}
impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(self.point(x, y));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(self.point(x, y));
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.0.quad_to(self.point(a, b), self.point(x, y));
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.0
            .curve_to(self.point(a, b), self.point(c, d), self.point(x, y));
    }
    fn close(&mut self) {
        self.0.close_path();
    }
}

struct Canvas(RenderContext);
impl Canvas {
    fn fill(&mut self, path: BezPath, c: Color32) {
        self.0.set_paint(AlphaColor::from_rgb8(c.r(), c.g(), c.b()));
        self.0.fill_path(&path);
    }
    fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, r: f64, c: Color32) {
        self.fill(RoundedRect::new(x, y, x + w, y + h, r).to_path(0.1), c);
    }
    fn text(&mut self, x: f32, y: f32, size: f32, c: Color32, s: &str) {
        let mut pen = Pen(BezPath::new(), x, y);
        let latin = FontRef::new(include_bytes!("../fonts/Inter.ttf")).unwrap();
        let han = FontRef::new(include_bytes!("../fonts/NotoSansSC.ttf")).unwrap();
        let weight = if size >= 22. { 650. } else { 465. };
        for ch in s.chars() {
            let face = if ch.is_ascii() { &latin } else { &han };
            let loc = face.axes().location([("wght", weight)]);
            let sz = Size::new(size);
            if let Some(id) = face.charmap().map(ch) {
                if let Some(outline) = face.outline_glyphs().get(id) {
                    let _ = outline.draw(DrawSettings::unhinted(sz, &loc), &mut pen);
                }
                pen.1 += face
                    .glyph_metrics(sz, &loc)
                    .advance_width(id)
                    .unwrap_or(size);
            }
        }
        self.fill(pen.0, c);
    }
    fn png(mut self) -> Result<Vec<u8>> {
        let mut image = Pixmap::new(1200, 675);
        self.0.flush();
        self.0.render(&mut image, &mut Resources::new());
        let rgba: Vec<u8> = image
            .data()
            .iter()
            .flat_map(|p| [p.r, p.g, p.b, p.a])
            .collect();
        let mut bytes = vec![];
        image::codecs::png::PngEncoder::new(&mut bytes).write_image(
            &rgba,
            1200,
            675,
            image::ExtendedColorType::Rgba8,
        )?;
        Ok(bytes)
    }
}

fn render(
    period: &Period,
    stats: &Stats,
    devices: usize,
    clients: usize,
    dark: bool,
    demo: bool,
) -> Result<Vec<u8>> {
    let c = palette(dark);
    let mut g = Canvas(RenderContext::new(1200, 675));
    g.rect(0., 0., 1200., 675., 0., c.canvas);
    g.rect(46., 43., 9., 39., 4., c.accent);
    g.text(73., 75., 34., c.ink, "AI 协作战报");
    g.text(
        46.,
        117.,
        19.,
        c.muted,
        &format!(
            "{}   —   {}     /     {} 台设备",
            period.since, period.until, devices
        ),
    );
    g.text(1022., 75., 35., c.accent, "Trellis");
    if demo {
        g.text(1061., 113., 18., c.muted, "演示数据");
    }
    g.rect(46., 146., 1108., 147., 24., c.hero);
    let tokens = if stats.measured == 0 {
        "—".into()
    } else {
        let digits = stats.total.total.to_string();
        let mut grouped = String::new();
        for (i, digit) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i) % 3 == 0 {
                grouped.push(',');
            }
            grouped.push(digit);
        }
        grouped
    };
    for (x, label, n) in [
        (78., "活跃天数", stats.activity.len().to_string()),
        (352., "主会话", stats.sessions.to_string()),
        (669., "已记录 Token", tokens),
    ] {
        g.text(x, 195., 20., c.muted, label);
        g.text(x, 259., (725. / n.len() as f32).min(48.), c.accent, &n);
    }
    g.rect(46., 315., 707., 265., 22., c.surface);
    g.text(74., 361., 23., c.ink, "协作足迹");
    let (from, to) = calendar(Some(period), period.until);
    let offset = from.weekday().num_days_from_monday() as usize;
    for (i, d) in from
        .iter_days()
        .take((to - from).num_days() as usize + 1)
        .enumerate()
    {
        let n = stats.activity.get(&d).copied().unwrap_or_default();
        let tint = match n {
            0 => 0.,
            1 => 0.36,
            2..=3 => 0.59,
            4..=7 => 0.8,
            _ => 1.,
        };
        let col = (i + offset) / 7;
        let row = (i + offset) % 7;
        g.rect(
            75. + col as f64 * 12.,
            402. + row as f64 * 14.,
            10.,
            12.,
            2.5,
            c.inset.lerp_to_gamma(shade(0), tint),
        );
    }
    g.text(
        74.,
        546.,
        16.,
        c.muted,
        &format!("{from}  —  {to}    ·    仅点亮所选时段"),
    );
    g.rect(774., 315., 380., 265., 22., c.surface);
    g.text(803., 361., 23., c.ink, "AI 会话分布");
    let mut distribution = stats
        .distribution
        .iter()
        .map(|(&k, &v)| (k, v))
        .collect::<Vec<_>>();
    distribution.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    if distribution.len() > 5 {
        let custom = stats.distribution.get("其他").copied().unwrap_or(0);
        distribution.retain(|(name, _)| *name != "其他");
        let other = custom + distribution.drain(4..).map(|(_, n)| n).sum::<usize>();
        distribution.push(("其他", other));
    }
    for (i, (name, n)) in distribution.into_iter().enumerate() {
        let y = 402. + i as f32 * 36.;
        let fraction = n as f64 / stats.sessions as f64;
        g.text(803., y, 16., c.body, name);
        g.rect(943., y as f64 - 10., 116., 7., 3.5, c.inset);
        g.rect(943., y as f64 - 10., 116. * fraction, 7., 3.5, shade(i));
        g.text(1073., y, 16., c.body, &format!("{:.0}%", 100. * fraction));
    }
    g.text(46., 635., 17., c.muted, &stats.coverage(clients));
    g.text(
        695.,
        635.,
        16.,
        c.muted,
        "按会话更新时间统计   ·   仅计已读取的本地用量",
    );
    g.png()
}

fn write_new(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf> {
    use trellis_local::storage;
    ensure!(
        name.starts_with("Trellis-")
            && name.ends_with(".png")
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-.".contains(&b)),
        "无效文件名"
    );
    if !storage::directory(dir)? {
        fs::create_dir(dir)?;
    }
    ensure!(storage::directory(dir)?, "不安全的导出目录");
    let path = dir.join(name);
    let mut f = fs::File::create_new(&path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(path)
}

pub(in super::super) fn export(
    root: &Path,
    period: &Period,
    stats: &Stats,
    devices: usize,
    clients: usize,
    dark: bool,
    demo: bool,
) -> Result<PathBuf> {
    let png = render(period, stats, devices, clients, dark, demo)?;
    let name = format!(
        "Trellis-{}-{}-{}.png",
        period.since,
        period.until,
        uuid::Uuid::new_v4().simple()
    );
    write_new(&root.join("reports"), &name, &png)
}

#[test]
fn png_is_independent_of_private_fields_and_refuses_overwrite() -> Result<()> {
    let date = NaiveDate::from_ymd_opt(2026, 8, 23).unwrap();
    let mut period = Period::for_date(date, "year", false)?;
    let mut results = vec![];
    for secret in ["private-path-A", "different-secret-B"] {
        let mut s = Stats::default();
        period.device = Some(secret.into());
        s.add(
            date,
            &vault::Session {
                agent: secret.into(),
                tokens: Some(TokenUsage {
                    input: 4,
                    output: 1,
                    total: 5,
                    ..Default::default()
                }),
                title: secret.into(),
                project: secret.into(),
                digest: secret.into(),
                workspace: secret.into(),
                remote: secret.into(),
                session_id: secret.into(),
                ..Default::default()
            },
        );
        s.add(
            date,
            &vault::Session {
                agent: "codex".into(),
                tokens: Some(TokenUsage {
                    input: 11,
                    output: 6,
                    total: 17,
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        let png = render(&period, &s, 1, 2, false, false)?;
        assert_ne!(png, render(&period, &s, 1, 2, true, false)?);
        let image = image::load_from_memory(&png)?;
        assert_eq!((image.width(), image.height()), (1200, 675));
        assert_eq!((s.measured, s.sessions, s.total.total), (2, 2, 22));
        results.push(png);
    }
    assert_eq!(results[0], results[1]);
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let path = write_new(&dir, "Trellis-1.png", &results[0])?;
    assert!(write_new(&dir, "Trellis-1.png", b"replace").is_err());
    assert!(write_new(&dir, "Trellis-../bad.png", &[]).is_err());
    assert_eq!(fs::read(&path)?, results[0]);
    fs::remove_file(path)?;
    fs::remove_dir(dir)?;
    Ok(())
}
