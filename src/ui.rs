use crate::schedule::{date_parts, Form, Now, Plan};
use std::f32::consts::{FRAC_PI_2, TAU};
use tiny_skia::*;

pub const WIDTH: i32 = 408;
pub const HEIGHT: i32 = 500;
pub const SHORT: i32 = 300;
const INK: u32 = 0x162442;
const BLUE: u32 = 0x345ff4;
const WHITE: u32 = 0xffffff;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Hide,
    Exit,
    Mode(bool),
    Step(bool, i32),
    Field(bool),
    Preset(usize),
    Reminder,
    ForceWhenLocked,
    Start,
    Later,
    Cancel,
}
use Key::*;

#[derive(Clone, Copy)]
pub struct Area(pub f32, pub f32, pub f32, pub f32);
impl Area {
    fn has(&self, x: f32, y: f32) -> bool {
        x >= self.0 && x < self.0 + self.2 && y >= self.1 && y < self.1 + self.3
    }
    fn inset(self, i: f32) -> Area {
        Area(self.0 + i, self.1 + i, self.2 - 2. * i, self.3 - 2. * i)
    }
}
pub struct Model {
    pub form: Form,
    pub plan: Option<Plan>,
    pub hover: Option<Key>,
    pub down: Option<Key>,
    pub focus: Option<Key>,
    pub typing: Option<(bool, u32, i64)>,
}
impl Model {
    pub fn new(n: Now) -> Self {
        Self {
            form: Form::new(n),
            plan: None,
            hover: None,
            down: None,
            focus: None,
            typing: None,
        }
    }
    pub fn clear(&mut self) {
        self.hover = None;
        self.down = None;
        self.focus = None;
        self.typing = None;
    }
    pub fn alert(&self) -> bool {
        self.plan.as_ref().is_some_and(|p| p.alert)
    }
    pub fn height(&self) -> i32 {
        if self.alert() {
            SHORT
        } else {
            HEIGHT
        }
    }
    pub fn input_center(&self, h: bool) -> f32 {
        match (self.form.fixed, h) {
            (true, true) => 108.,
            (true, false) => 264.,
            (false, true) => 101.,
            (false, false) => 261.,
        }
    }
    pub fn bounds(&self, k: Key) -> Area {
        let y = if self.alert() { 228. } else { 391. };
        match k {
            Hide => Area(319., 7., 43., 40.),
            Exit => Area(362., 7., 43., 40.),
            Mode(f) => Area(if f { 204. } else { 26. }, 60., 178., 46.),
            Step(h, inc) => Area(
                self.input_center(h) - 38.,
                if inc == 1 { 111. } else { 206. },
                76.,
                32.,
            ),
            Field(h) => Area(self.input_center(h) - 46., 143., 92., 63.),
            Preset(i) => Area(26. + 91.5 * i as f32, 245., 81.5, 36.),
            Reminder => Area(26., 291., 356., 38.),
            ForceWhenLocked => Area(26., 332., 356., 50.),
            Start => Area(26., 391., 356., 52.),
            Later => Area(26., y, 172., 52.),
            Cancel => Area(210., y, 172., 52.),
        }
    }
    pub fn targets(&self, tab: bool) -> Vec<Key> {
        let mut keys = if self.plan.is_none() {
            vec![
                Mode(false),
                Mode(true),
                Field(true),
                Field(false),
                Preset(0),
                Preset(1),
                Preset(2),
                Preset(3),
                Reminder,
                ForceWhenLocked,
                Start,
            ]
        } else {
            vec![Later, Cancel]
        };
        if self.plan.is_none() && !tab {
            keys.extend([
                Step(true, 1),
                Step(true, -1),
                Step(false, 1),
                Step(false, -1),
            ])
        }
        if !self.alert() {
            keys.extend([Hide, Exit])
        }
        keys
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<Key> {
        self.targets(false)
            .into_iter()
            .find(|&k| self.bounds(k).has(x, y))
    }
    pub fn tab(&mut self, reverse: bool) {
        let mut keys = self.targets(true);
        if reverse {
            keys.reverse()
        }
        let i = keys
            .iter()
            .position(|&k| self.focus == Some(k))
            .map(|i| (i + 1) % keys.len())
            .unwrap_or(0);
        self.focus = Some(keys[i]);
        self.typing = None;
    }
    pub fn digit(&mut self, v: u32, n: Now) {
        if self.plan.is_some() {
            return;
        }
        let h = match self.focus {
            Some(Field(h)) => h,
            _ => true,
        };
        let prev = self
            .typing
            .filter(|&(hour, _, at)| hour == h && n.ticks - at <= 1600);
        let candidate = prev.map_or(v, |(_, first, _)| first * 10 + v);
        let value = if candidate > self.form.max(h) {
            v
        } else {
            candidate
        };
        self.form.put(h, value);
        self.focus = Some(Field(h));
        if prev.is_some() || v * 10 > self.form.max(h) {
            self.typing = None;
            if h {
                self.focus = Some(Field(false))
            }
        } else {
            self.typing = Some((h, v, n.ticks))
        }
    }
}
pub struct Label {
    pub s: String,
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub color: u32,
    pub weight: i32,
    pub latin: bool,
}
pub struct Frame {
    pub pix: Pixmap,
    pub labels: Vec<Label>,
    pub scale: f32,
}
fn color(c: u32, a: u8) -> Color {
    Color::from_rgba8((c >> 16) as u8, (c >> 8) as u8, c as u8, a)
}
fn gradient(y: f32, end: f32, a: u32, b: u32) -> Shader<'static> {
    LinearGradient::new(
        Point::from_xy(0., y),
        Point::from_xy(0., end),
        vec![
            GradientStop::new(0., color(a, 255)),
            GradientStop::new(1., color(b, 255)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    )
    .unwrap()
}
fn rect_path(Area(x, y, w, h): Area, r: f32) -> Path {
    let r = r.min(w / 2.).min(h / 2.);
    let k = r * 0.5522848;
    let b = y + h;
    let e = x + w;
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(e - r, y);
    p.cubic_to(e - r + k, y, e, y + r - k, e, y + r);
    p.line_to(e, b - r);
    p.cubic_to(e, b - r + k, e - r + k, b, e - r, b);
    p.line_to(x + r, b);
    p.cubic_to(x + r - k, b, x, b - r + k, x, b - r);
    p.line_to(x, y + r);
    p.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    p.close();
    p.finish().unwrap()
}
impl Frame {
    fn tr(&self) -> Transform {
        Transform::from_scale(self.scale, self.scale)
    }
    fn fill(&mut self, p: &Path, shader: Shader) {
        let mut paint = Paint::default();
        paint.shader = shader;
        self.pix
            .fill_path(p, &paint, FillRule::Winding, self.tr(), None)
    }
    fn stroke(&mut self, p: &Path, s: Shader, w: f32) {
        let mut paint = Paint::default();
        paint.shader = s;
        let stroke = Stroke {
            width: w,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        self.pix.stroke_path(p, &paint, &stroke, self.tr(), None);
    }
    fn solid(&mut self, area: Area, r: f32, c: u32, a: u8) {
        self.fill(&rect_path(area, r), Shader::SolidColor(color(c, a)))
    }
    fn outline(&mut self, area: Area, r: f32, c: u32, a: u8, w: f32) {
        self.stroke(&rect_path(area, r), Shader::SolidColor(color(c, a)), w)
    }
    fn circle(&mut self, x: f32, y: f32, r: f32, c: u32, a: u8) {
        self.fill(
            &PathBuilder::from_circle(x, y, r).unwrap(),
            Shader::SolidColor(color(c, a)),
        );
    }
    fn line(&mut self, pts: &[(f32, f32)], col: u32, w: f32) {
        let mut b = PathBuilder::new();
        b.move_to(pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            b.line_to(x, y)
        }
        self.stroke(&b.finish().unwrap(), Shader::SolidColor(color(col, 255)), w)
    }
    fn ring(&mut self, x: f32, y: f32, r: f32, start: f32, sweep: f32, w: f32, s: Shader) {
        let steps = (r * sweep.abs()).ceil().max(4.) as usize;
        let mut b = PathBuilder::new();
        for i in 0..=steps {
            let t = start + sweep * i as f32 / steps as f32;
            let (u, v) = (x + r * t.cos(), y + r * t.sin());
            if i == 0 {
                b.move_to(u, v)
            } else {
                b.line_to(u, v)
            }
        }
        if let Some(p) = b.finish() {
            self.stroke(&p, s, w)
        }
    }
    fn text(&mut self, s: impl Into<String>, x: f32, y: f32, size: f32, c: u32, bold: bool) {
        self.labels.push(Label {
            s: s.into(),
            x,
            y,
            size,
            color: c,
            weight: if bold { 700 } else { 400 },
            latin: false,
        })
    }
    fn num(&mut self, s: impl Into<String>, x: f32, y: f32, size: f32, c: u32) {
        self.labels.push(Label {
            s: s.into(),
            x,
            y,
            size,
            color: c,
            weight: 600,
            latin: true,
        })
    }
    fn pair(&mut self, v: i64, x: f32, y: f32, size: f32, dx: f32, c: u32) {
        self.num((v / 10).to_string(), x - dx / 2., y, size, c);
        self.num((v % 10).to_string(), x + dx / 2., y, size, c);
    }
    fn bell(&mut self, x: f32, y: f32, s: f32, c: u32) {
        let mut p = PathBuilder::new();
        p.move_to(-7.5, 5.5);
        p.quad_to(-9.4, 5.5, -8.3, 3.6);
        p.quad_to(-6.2, 0., -6.2, -3.);
        p.cubic_to(-6.2, -11., 6.2, -11., 6.2, -3.);
        p.quad_to(6.2, 0., 8.3, 3.6);
        p.quad_to(9.4, 5.5, 7.5, 5.5);
        p.close();
        p.move_to(-2.4, 8.7);
        p.quad_to(0., 11.4, 2.4, 8.7);
        let p = p
            .finish()
            .unwrap()
            .transform(Transform::from_row(s, 0., 0., s, x, y))
            .unwrap();
        self.stroke(&p, Shader::SolidColor(color(c, 255)), 1.83 * s);
        self.circle(x, y - 9.1 * s, 1.4 * s, c, 255)
    }
    fn icon(&mut self, icon: &Pixmap, x: f32, y: f32, w: f32) {
        let tr = Transform::from_row(
            w * self.scale / icon.width() as f32,
            0.,
            0.,
            w * self.scale / icon.width() as f32,
            x * self.scale,
            y * self.scale,
        );
        self.pix.draw_pixmap(
            0,
            0,
            icon.as_ref(),
            &PixmapPaint {
                quality: FilterQuality::Bicubic,
                ..Default::default()
            },
            tr,
            None,
        );
    }
    fn title(&mut self, dark: bool, icon: &Pixmap) {
        self.icon(icon, 20., 15.5, 23.);
        self.text(
            "定时关机",
            83.,
            27.,
            15.,
            if dark { WHITE } else { INK },
            true,
        );
        let c = if dark { 0xf0f4ff } else { 0x37435a };
        self.line(&[(334.5, 27.5), (345.5, 27.5)], c, 1.35);
        self.line(&[(378.3, 22.3), (387.7, 31.7)], c, 1.35);
        self.line(&[(378.3, 31.7), (387.7, 22.3)], c, 1.35);
    }
    fn date(&mut self, n: Now, end: i64, dark: bool) {
        let (day, clock) = date_parts(n, end);
        let (a, b, y, sz) = if dark {
            (0xf1f6ff, WHITE, 249., 15.)
        } else {
            (0x58687f, 0x2955d4, 469., 14.)
        };
        let before = if dark { day } else { format!("预计{day}") };
        let w1 = before.chars().count() as f32 * sz;
        let w2 = (sz + 2.) * 2.55;
        let left = 204. - (w1 + w2 + 12. + 2. * sz) / 2.;
        self.text(before, left + w1 / 2., y, sz, a, false);
        self.num(clock, left + w1 + 6. + w2 / 2., y, sz + 2., b);
        self.text("关机", left + w1 + w2 + 12. + sz, y, sz, a, false)
    }
    fn toggle(&mut self, y: f32, on: bool, accent: u32) {
        self.solid(
            Area(342., y - 11., 40., 22.),
            11.,
            if on { accent } else { 0xa3afc1 },
            255,
        );
        self.circle(if on { 371. } else { 353. }, y, 8.5, WHITE, 255);
    }
    fn setup(&mut self, m: &Model, n: Now) {
        let form = &m.form;
        self.solid(Area(26., 60., 356., 46.), 11.5, 0xe8edf6, 255);
        for fixed in [false, true] {
            let selected = form.fixed == fixed;
            let x = if fixed { 293. } else { 115. };
            let c = if selected { 0x305bec } else { 0x57657d };
            if selected {
                self.solid(Area(x - 86., 65., 172., 39.5), 9., 0x233656, 20);
                self.solid(Area(x - 86., 63.5, 172., 39.), 9., WHITE, 255);
            }
            let k = x - if fixed { 34.5 } else { 26.5 };
            let cy = if fixed { 83. } else { 84.4 };
            self.ring(
                k,
                cy,
                if fixed { 7.5 } else { 6.9 },
                0.,
                TAU,
                1.65,
                Shader::SolidColor(color(c, 255)),
            );
            if fixed {
                self.line(&[(k, 78.6), (k, 83.), (k + 3.1, 85.)], c, 1.5)
            } else {
                self.line(&[(k - 2.2, 74.6), (k + 2.2, 74.6)], c, 1.75);
                self.line(&[(k, 74.6), (k, 77.3)], c, 1.75);
                self.line(&[(k + 5., 79.5), (k + 6.8, 77.7)], c, 1.7);
                self.line(&[(k, 84.4), (k + 2.7, 81.5)], c, 1.65);
            }
            self.text(
                if fixed { "指定时间" } else { "倒计时" },
                x + 13.,
                83.,
                15.,
                c,
                selected,
            );
        }
        for h in [true, false] {
            let x = m.input_center(h);
            let unit = match (form.fixed, h) {
                (false, true) => "小时",
                (false, false) => "分钟",
                (true, true) => "时",
                (true, false) => "分",
            };
            self.pair(
                form.part(h) as i64,
                x,
                174.,
                68.,
                39.,
                if m.focus == Some(Field(h)) { BLUE } else { INK },
            );
            self.text(
                unit,
                x + if form.fixed { 57. } else { 65. },
                191.,
                17.,
                0x516078,
                false,
            );
            for (y, t) in [(127., 1.), (222., -1.)] {
                self.line(
                    &[
                        (x - 6., y + t * 2.9),
                        (x, y - t * 2.9),
                        (x + 6., y + t * 2.9),
                    ],
                    0x77859a,
                    1.9,
                );
            }
        }
        for (i, v) in form.choices().into_iter().enumerate() {
            let r = m.bounds(Preset(i));
            let x = r.0 + r.2 / 2.;
            let active = v == form.value();
            self.solid(r, 9., if active { 0xedf3ff } else { 0xf7f9fc }, 255);
            self.outline(
                r,
                9.,
                if active { 0x5a80ff } else { 0xdfe5ee },
                255,
                if active { 1.2 } else { 1. },
            );
            let c = if active { 0x2957eb } else { 0x46546c };
            if form.fixed {
                self.num(format!("{:02}:{:02}", v / 60, v % 60), x, 263., 16., c)
            } else {
                self.text(
                    ["15 分钟", "30 分钟", "1 小时", "2 小时"][i],
                    x,
                    263.,
                    14.,
                    c,
                    active,
                )
            }
        }
        self.bell(36., 310., 0.84, 0x445574);
        self.text("关机前 1 分钟提醒", 118., 310., 15., 0x2a3954, false);
        self.toggle(310., form.remind, BLUE);
        self.line(&[(27., 331.), (381., 331.)], 0xe8ecf2, 1.);
        let lock_color = if form.force_when_locked {
            0xac510b
        } else {
            0x445574
        };
        self.ring(
            36.,
            346.,
            4.6,
            TAU * 0.5,
            TAU * 0.5,
            1.55,
            Shader::SolidColor(color(lock_color, 255)),
        );
        self.outline(Area(29., 346., 14., 11.), 2.6, lock_color, 255, 1.5);
        self.line(&[(36., 350.), (36., 353.)], lock_color, 1.55);
        self.text("锁屏时允许强制关机", 123.5, 349., 15., 0x2a3954, false);
        self.text(
            "仅本次有效，未保存的内容可能丢失",
            160.,
            370.,
            13.,
            if form.force_when_locked {
                0x9f4b0d
            } else {
                0x5d6b80
            },
            false,
        );
        self.toggle(355., form.force_when_locked, 0xc06313);
        let button = m.bounds(Start);
        let plan = form.plan(n);
        if plan.is_ok() {
            for (dy, a) in [(6., 6), (4., 9), (2., 14)] {
                self.solid(Area(26., 391. + dy, 356., 52.), 12., BLUE, a)
            }
            self.fill(
                &rect_path(button, 12.),
                gradient(390., 442., 0x457bff, 0x3455ec),
            );
        } else {
            self.solid(button, 12., 0xa8b8d4, 255)
        }
        let x = if form.fixed { 147. } else { 156. };
        self.ring(
            x,
            418.,
            7.65,
            -0.95,
            5.04,
            2.,
            Shader::SolidColor(color(WHITE, 255)),
        );
        self.line(&[(x, 408.3), (x, 417.)], WHITE, 1.95);
        self.text(
            if form.fixed {
                "开启定时关机"
            } else {
                "开始倒计时"
            },
            219.,
            417.,
            17.,
            WHITE,
            true,
        );
        match plan {
            Ok(p) => self.date(n, p.target(n), false),
            Err(e) => self.text(e, 204., 469., 14., 0xab462f, false),
        }
    }
    fn running(&mut self, m: &Model, p: &Plan, n: Now) {
        let secs = p.seconds(n);
        if !p.alert {
            let angle = TAU * (p.left(n) as f32 / p.span as f32).clamp(0., 1.);
            let (x, y, r) = (204., 202., 137.);
            let (u, v) = (x + r * angle.sin(), y - r * angle.cos());
            if angle > 0.0001 {
                self.ring(
                    x,
                    y,
                    r,
                    -FRAC_PI_2,
                    angle,
                    9.,
                    Shader::SolidColor(color(0x88ccff, 42)),
                );
                self.ring(
                    x,
                    y,
                    r,
                    -FRAC_PI_2,
                    angle,
                    5.5,
                    gradient(64., 315., 0x78aeff, 0x99f9ff),
                );
            }
            for i in (7..=16).rev() {
                self.circle(u, v, i as f32, 0xbef5ff, 15)
            }
            self.circle(u, v, 6.65, 0x98eeff, 255);
            self.circle(u, v, 5.8, 0xf4ffff, 255);
            for (i, part) in [(0, secs / 3600), (1, secs / 60 % 60), (2, secs % 60)] {
                self.pair(part, 133.6 + 70.4 * i as f32, 201., 50., 28., WHITE);
            }
            for x in [168.8, 239.2] {
                for y in [194., 208.5] {
                    self.circle(x, y, 2.75, WHITE, 255)
                }
            }
            self.date(n, p.target(n), true);
            if p.force_when_locked {
                self.text(
                    if p.remind {
                        "提前 1 分钟提醒 · 锁屏时可强制关机"
                    } else {
                        "提醒已关闭 · 锁屏时可强制关机"
                    },
                    204.,
                    469.,
                    14.,
                    0xffdfaa,
                    false,
                );
            } else {
                self.bell(138., 469., 0.69, 0xceddf7);
                self.text(
                    if p.remind {
                        "关机前 1 分钟提醒"
                    } else {
                        "已关闭关机前提醒"
                    },
                    216.,
                    469.,
                    14.,
                    0xd3e2ff,
                    false,
                );
            }
        } else {
            self.text("电脑将在", 137., 112., 21., WHITE, true);
            self.num(secs.to_string(), 204., 110., 33., 0xffe197);
            self.text("秒后关机", 271., 112., 21., WHITE, true);
            self.text(
                if p.force_when_locked {
                    "锁屏时可强制关机，请先保存文件"
                } else {
                    "请及时保存文件"
                },
                204.,
                153.,
                15.,
                0xe7efff,
                false,
            )
        }
        let r = m.bounds(Later);
        self.solid(r, 12., 0x102353, 140);
        self.solid(r, 12., 0xd1deff, 36);
        self.outline(r, 12., 0xd5ebff, 102, 1.1);
        let cy = r.1 + 26.;
        self.line(&[(54., cy), (66., cy)], WHITE, 1.9);
        self.line(&[(60., cy - 6.), (60., cy + 6.)], WHITE, 1.9);
        self.text("延后 10 分钟", 123., cy, 15.5, WHITE, true);
        self.solid(m.bounds(Cancel), 12., WHITE, 255);
        self.text("取消关机", 296., cy, 16., 0x193473, true)
    }
}
pub struct Art {
    night: Pixmap,
    alert: Pixmap,
    icon: Pixmap,
    cache: Option<(u32, u32, u8, Pixmap)>,
}
impl Art {
    pub fn new() -> Self {
        Art {
            night: Pixmap::decode_png(include_bytes!("../assets/night.png")).unwrap(),
            alert: Pixmap::decode_png(include_bytes!("../assets/alert.png")).unwrap(),
            icon: Pixmap::decode_png(include_bytes!("../assets/moon.png")).unwrap(),
            cache: None,
        }
    }
    pub fn render(&mut self, m: &Model, n: Now, w: u32, h: u32) -> Frame {
        let scale = w as f32 / WIDTH as f32;
        let page = if m.alert() {
            2
        } else if m.plan.is_some() {
            1
        } else {
            0
        };
        if !self
            .cache
            .as_ref()
            .is_some_and(|k| k.0 == w && k.1 == h && k.2 == page)
        {
            let mut p = Pixmap::new(w, h).unwrap();
            if page == 0 {
                let mut paint = Paint::default();
                paint.shader = LinearGradient::new(
                    Point::from_xy(0., 0.),
                    Point::from_xy(0., h as f32),
                    vec![
                        GradientStop::new(0., color(0xf4f8ff, 255)),
                        GradientStop::new(0.56, color(WHITE, 255)),
                        GradientStop::new(1., color(0xfafcff, 255)),
                    ],
                    SpreadMode::Pad,
                    Transform::identity(),
                )
                .unwrap();
                p.fill_rect(
                    Rect::from_xywh(0., 0., w as f32, h as f32).unwrap(),
                    &paint,
                    Transform::identity(),
                    None,
                )
            } else {
                let src = if page == 1 { &self.night } else { &self.alert };
                p.draw_pixmap(
                    0,
                    0,
                    src.as_ref(),
                    &PixmapPaint {
                        quality: FilterQuality::Bicubic,
                        ..Default::default()
                    },
                    Transform::from_scale(
                        w as f32 / src.width() as f32,
                        h as f32 / src.height() as f32,
                    ),
                    None,
                )
            }
            self.cache = Some((w, h, page, p));
        }
        let mut cv = Frame {
            pix: self.cache.as_ref().unwrap().3.clone(),
            scale,
            labels: Vec::with_capacity(20),
        };
        if page != 2 {
            cv.title(page == 1, &self.icon)
        }
        if let Some(ref p) = m.plan {
            cv.running(m, p, n)
        } else {
            cv.setup(m, n)
        }
        if let Some(k) = m.hover {
            let r = m.bounds(k);
            let tint = if k == Exit {
                0xf05055
            } else if k == Start || (page > 0 && k != Cancel) {
                WHITE
            } else {
                0x3567ef
            };
            let alpha = if m.down == Some(k) {
                57
            } else if k == Exit {
                44
            } else if tint == WHITE {
                29
            } else {
                21
            };
            cv.solid(
                r.inset(
                    if matches!(k, Hide | Exit | Mode(_) | Reminder | ForceWhenLocked) {
                        3.
                    } else {
                        0.
                    },
                ),
                9.,
                tint,
                alpha,
            );
        }
        if let Some(k) = m.focus {
            cv.outline(
                m.bounds(k).inset(-2.),
                10.,
                if page == 0 { BLUE } else { 0xb1efff },
                210,
                1.5,
            )
        }
        cv
    }
}
