//! Grid dashboards: widgets placed on a grid, filling a fullscreen window, a
//! sidebar, a panel or an ordinary window. Each widget scales to its cell;
//! what each one draws is in [`crate::widgets`].

use crate::anim::{ease_out_cubic, stagger};
use crate::hud::{self, Anchor, glow_stroke};
pub use crate::widgets::GridModel;
use crate::widgets::{self, Cx, body, line};
use hikari_core::dashboard::{Dashboard, Mode, Widget as Placed};
use iced::widget::canvas::{self, Cache, Frame, Geometry};
use iced::{Point, Rectangle, Renderer, Size, mouse};

/// Whether the last dashboard was drawn by the software renderer, which
/// cannot keep moving dashboards at full speed.
pub static SOFTWARE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub struct GridView<'a> {
    pub model: GridModel<'a>,
    pub still: &'a Cache,
}

/// The small orb over a dashboard shown in the HUD's place. A canvas of its
/// own, stacked on top: the GPU renderer draws all text in a layer after all
/// shapes, so the dashboard's text would show through it otherwise.
pub struct PipView<'a> {
    pub model: GridModel<'a>,
}

impl<Message> canvas::Program<Message> for PipView<'_> {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &iced::Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let m = &self.model;
        let size = bounds.size();
        let fade = stagger(ease_out_cubic(m.reveal), 0.2, 1.0);
        let mut f = Frame::new(renderer, size);
        if fade > 0.0 {
            widgets::voice::pip(&mut f, m, size, unit(m.dashboard, size), fade);
        }
        vec![f.into_geometry()]
    }
}

/// Each widget's rectangle in a window of `size`, leaving `margin` around
/// the edge and `gap` between cells.
pub fn cells(d: &Dashboard, size: Size, margin: f32, gap: f32) -> Vec<(&Placed, Rectangle)> {
    let [cols, rows] = d.grid;
    let (cols, rows) = (f32::from(cols.max(1)), f32::from(rows.max(1)));
    let inner = Size::new((size.width - 2.0 * margin).max(1.0), (size.height - 2.0 * margin).max(1.0));
    let (cw, ch) = (inner.width / cols, inner.height / rows);
    d.widgets
        .iter()
        .map(|w| {
            let x = margin + f32::from(w.at[0]) * cw + gap / 2.0;
            let y = margin + f32::from(w.at[1]) * ch + gap / 2.0;
            let width = (f32::from(w.size[0]) * cw - gap).max(1.0);
            let height = (f32::from(w.size[1]) * ch - gap).max(1.0);
            (w, Rectangle { x, y, width, height })
        })
        .collect()
}

/// Sizes: one unit is a logical pixel in docked windows, and scales with
/// the window when the dashboard fills a monitor.
pub fn unit(d: &Dashboard, size: Size) -> f32 {
    match d.mode {
        Mode::Fullscreen => (size.width / 1920.0).min(size.height / 1080.0).max(0.4),
        _ => 1.0,
    }
}

impl<Message> canvas::Program<Message> for GridView<'_> {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &iced::Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let m = &self.model;
        let size = bounds.size();
        let u = unit(m.dashboard, size);
        let margin = if m.dashboard.mode == Mode::Fullscreen { 28.0 * u } else { 12.0 * u };
        let gap = 14.0 * u;
        let cells = cells(m.dashboard, size, margin, gap);
        let fade = stagger(ease_out_cubic(m.reveal), 0.2, 1.0);
        let software = matches!(renderer, iced_renderer::fallback::Renderer::Secondary(_));
        SOFTWARE.store(software, std::sync::atomic::Ordering::Relaxed);
        // The background is in the cached layer: anything drawn afresh is
        // repainted every frame by the software renderer.
        let still = self.still.draw(renderer, size, |f| {
            hud::background(f, size, m.theme, m.background);
            for (w, r) in &cells {
                draw_frame(f, m, &w.kind, *r, u);
                if fade > 0.0
                    && let Some(widget) = widgets::find(&w.kind)
                {
                    let cx = Cx { m, u, fade, settings: &w.settings, software };
                    widget.still(f, &cx, if widget.title().is_some() { body(*r, u) } else { *r });
                }
            }
        });
        let mut f = Frame::new(renderer, size);
        if fade > 0.0 {
            for (w, r) in &cells {
                let Some(widget) = widgets::find(&w.kind) else { continue };
                let cx = Cx { m, u, fade, settings: &w.settings, software };
                let area = if widget.title().is_some() { body(*r, u) } else { *r };
                widget.draw(&mut f, &cx, area);
            }
        }
        vec![still, f.into_geometry()]
    }
}

/// Brackets on each widget's corners, and a title on the panels that have one.
fn draw_frame(f: &mut Frame, m: &GridModel<'_>, kind: &str, r: Rectangle, u: f32) {
    let th = m.theme;
    let c = &th.colors;
    let a = ease_out_cubic(m.reveal);
    let Some(widget) = widgets::find(kind) else { return };
    let Some(title) = widget.title() else {
        // Untitled widgets (clocks, headers, the globe) float free.
        return;
    };
    let arm = (14.0 * u).min(r.width / 4.0).min(r.height / 4.0);
    let brackets = hud::corner_brackets(r.position(), r.size(), arm, stagger(a, 0.0, 0.6));
    glow_stroke(f, &brackets, c.secondary, u, 0.45, th.glow * 0.3);
    // A faint panel behind the body.
    f.fill_rectangle(r.position(), r.size(), hud::color(c.secondary, 0.025 * a));
    let fade = stagger(a, 0.3, 1.0);
    let x = r.x + 14.0 * u;
    let y = r.y + 18.0 * u;
    crate::hud::Label {
        family: &th.fonts.sans,
        weight: iced::font::Weight::Medium,
        size: 10.5 * u,
        tracking: 0.32,
        color: hud::color(c.primary, fade),
    }
    .draw(f, title, Point::new(x, y), Anchor::Left);
    line(
        f,
        Point::new(x, y + 12.0 * u),
        Point::new(r.x + r.width - 14.0 * u, y + 12.0 * u),
        c.secondary,
        u,
        0.3 * fade,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widgets_fill_their_cells() {
        let d: Dashboard = Dashboard::parse(
            "strip",
            "grid = [1, 12]\n[[widgets]]\nkind = \"clock\"\nat = [0, 0]\nsize = [1, 2]\n[[widgets]]\nkind = \"transcript\"\nat = [0, 6]\nsize = [1, 6]\n",
        )
        .unwrap()
        .0;
        // One column, twelve rows, in a 380×1210 window with a 5 px margin and no gaps.
        let c = cells(&d, Size::new(380.0, 1210.0), 5.0, 0.0);
        assert_eq!(c[0].0.kind, "clock");
        assert_eq!(c[0].1, Rectangle { x: 5.0, y: 5.0, width: 370.0, height: 200.0 });
        let transcript = c.iter().find(|(w, _)| w.kind == "transcript").unwrap().1;
        assert_eq!(transcript.y + transcript.height, 1205.0);
    }

    #[test]
    fn built_in_dashboards_use_known_widgets() {
        for d in hikari_core::dashboard::Dashboards::from_sources(&[]).all() {
            for w in &d.widgets {
                assert!(widgets::find(&w.kind).is_some(), "{}: {}", d.id, w.kind);
            }
        }
    }
}
