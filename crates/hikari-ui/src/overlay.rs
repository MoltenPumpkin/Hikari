//! Small windows over everything: the monitor cards `hikari monitors identify`
//! shows, and toasts.

use crate::anim::ease_out_cubic;
use crate::hud::{self, Anchor, Label, color, glow_stroke};
use hikari_core::ipc::{IdentifyCard, Toast};
use hikari_core::theme::Theme;
use iced::font::Weight;
use iced::widget::canvas::{self, Frame, Geometry, Path};
use iced::{Point, Rectangle, Renderer, Size, mouse};

/// Logical size of an identify card.
pub const CARD: Size = Size::new(640.0, 300.0);

pub struct IdentifyView<'a> {
    pub card: &'a IdentifyCard,
    pub theme: &'a Theme,
    pub reveal: f32,
    pub background: f32,
}

pub struct ToastView<'a> {
    pub toast: &'a Toast,
    pub theme: &'a Theme,
    pub reveal: f32,
    pub background: f32,
}

fn panel(f: &mut Frame, size: Size, theme: &Theme, a: f32, background: f32, accent: hikari_core::color::Rgba, u: f32) {
    hud::background(f, size, theme, background * a);
    let inset = 2.0 * u;
    let brackets = hud::corner_brackets(
        Point::new(inset, inset),
        Size::new(size.width - 2.0 * inset, size.height - 2.0 * inset),
        18.0 * u,
        a,
    );
    glow_stroke(f, &brackets, accent, 1.5 * u, 0.85 * a, theme.glow * 0.4);
}

impl<Message> canvas::Program<Message> for IdentifyView<'_> {
    type State = ();

    fn draw(
        &self,
        (): &(),
        renderer: &Renderer,
        _: &iced::Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let size = bounds.size();
        let th = self.theme;
        let c = &th.colors;
        let a = ease_out_cubic(self.reveal);
        let u = (size.width / CARD.width).min(size.height / CARD.height).max(0.3);
        let mut f = Frame::new(renderer, size);
        panel(&mut f, size, th, a, self.background.max(0.88), c.primary, u);
        let sans = th.fonts.sans.as_str();
        let mono = th.fonts.mono.as_str();
        let card = self.card;
        // The number, big, on the left.
        let num = card.number.to_string();
        let nx = 40.0 * u + 90.0 * u;
        let big = Label {
            family: mono,
            weight: Weight::ExtraLight,
            size: 190.0 * u,
            tracking: -0.02,
            color: color(c.primary, a),
        };
        big.draw(&mut f, &num, Point::new(nx, size.height / 2.0), Anchor::Center);
        let rule_x = 240.0 * u;
        glow_stroke(
            &mut f,
            &Path::line(Point::new(rule_x, 50.0 * u), Point::new(rule_x, size.height - 50.0 * u)),
            c.secondary,
            1.0 * u,
            0.5 * a,
            0.0,
        );
        // Name, facts, what to call it and what is on it, on the right.
        let x = rule_x + 34.0 * u;
        let w = size.width - x - 34.0 * u;
        let s = &card.screen;
        let name =
            Label { family: sans, weight: Weight::Light, size: 30.0 * u, tracking: 0.0, color: color(c.text, a) };
        let mut y = 74.0 * u;
        let title = if name.width(&s.label) > w {
            hud::wrap(&name, &s.label, w).into_iter().next().unwrap_or_default()
        } else {
            s.label.clone()
        };
        name.draw(&mut f, &title, Point::new(x, y), Anchor::Left);
        y += 34.0 * u;
        let micro = |size: f32, tone, alpha: f32| Label {
            family: sans,
            weight: Weight::Medium,
            size: size * u,
            tracking: 0.3,
            color: color(tone, alpha * a),
        };
        let primary = if s.primary { " · PRIMARY" } else { "" };
        micro(11.0, c.text_dim, 1.0).draw(
            &mut f,
            &format!("{} · {}×{}{primary}", s.connector, s.width_px, s.height_px),
            Point::new(x, y),
            Anchor::Left,
        );
        y += 40.0 * u;
        micro(10.0, c.primary, 1.0).draw(&mut f, "SAY", Point::new(x, y), Anchor::Left);
        let say: Vec<String> =
            card.aliases.iter().filter(|a| a.parse::<u32>().is_err()).map(|a| a.to_uppercase()).collect();
        let say = if say.is_empty() {
            format!("MONITOR {}", card.number)
        } else {
            format!("MONITOR {} · {}", card.number, say.join(" · "))
        };
        let line = Label {
            family: sans,
            weight: Weight::Normal,
            size: 15.0 * u,
            tracking: 0.05,
            color: color(c.text, 0.9 * a),
        };
        for (i, l) in hud::wrap(&line, &say, w).iter().take(2).enumerate() {
            line.draw(&mut f, l, Point::new(x, y + (20.0 + 20.0 * i as f32) * u), Anchor::Left);
        }
        y += 72.0 * u;
        micro(10.0, c.primary, 1.0).draw(&mut f, "SHOWS", Point::new(x, y), Anchor::Left);
        let shows = if card.dashboards.is_empty() {
            "NOTHING".to_string()
        } else {
            card.dashboards.join(" · ").to_uppercase()
        };
        let shows = hud::wrap(&line, &shows, w).into_iter().next().unwrap_or_default();
        line.draw(&mut f, &shows, Point::new(x, y + 20.0 * u), Anchor::Left);
        vec![f.into_geometry()]
    }
}

impl<Message> canvas::Program<Message> for ToastView<'_> {
    type State = ();

    fn draw(
        &self,
        (): &(),
        renderer: &Renderer,
        _: &iced::Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let size = bounds.size();
        let th = self.theme;
        let c = &th.colors;
        let a = ease_out_cubic(self.reveal);
        let u = (size.height / 118.0).clamp(0.4, 3.0);
        let accent = if self.toast.warning { c.warning } else { c.primary };
        let mut f = Frame::new(renderer, size);
        panel(&mut f, size, th, a, self.background.max(0.9), accent, u);
        f.fill_rectangle(Point::new(14.0 * u, 18.0 * u), Size::new(3.0 * u, size.height - 36.0 * u), color(accent, a));
        let sans = th.fonts.sans.as_str();
        let x = 32.0 * u;
        let w = size.width - x - 22.0 * u;
        let title =
            Label { family: sans, weight: Weight::Medium, size: 13.0 * u, tracking: 0.3, color: color(accent, a) };
        let t = hud::wrap(&title, &self.toast.title.to_uppercase(), w).into_iter().next().unwrap_or_default();
        title.draw(&mut f, &t, Point::new(x, 30.0 * u), Anchor::Left);
        let body = Label {
            family: sans,
            weight: Weight::Light,
            size: 14.5 * u,
            tracking: 0.0,
            color: color(c.text, 0.92 * a),
        };
        let mut lines = hud::wrap(&body, &self.toast.body, w);
        if lines.len() > 3 {
            lines.truncate(3);
            lines[2].push('…');
        }
        for (i, l) in lines.iter().enumerate() {
            body.draw(&mut f, l, Point::new(x, 56.0 * u + i as f32 * 19.0 * u), Anchor::Left);
        }
        vec![f.into_geometry()]
    }
}
