//! A short-lived Wayland connection that lists globals and outputs.

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_output, wl_registry};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::xdg::xdg_output::zv1::client::{zxdg_output_manager_v1, zxdg_output_v1};

/// What the compositor told us.
#[derive(Debug, Clone, Default)]
pub struct WaylandProbe {
    pub globals: Vec<String>,
    pub outputs: Vec<WaylandOutput>,
}

/// One `wl_output`, with its `xdg_output` logical geometry when available.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WaylandOutput {
    /// Connector name, e.g. `DP-1` (`wl_output` v4 or `xdg_output` v2).
    pub name: String,
    pub description: String,
    pub make: String,
    pub model: String,
    pub width_mm: u32,
    pub height_mm: u32,
    pub mode_width: u32,
    pub mode_height: u32,
    pub refresh_mhz: u32,
    pub integer_scale: i32,
    pub logical: Option<(i32, i32, i32, i32)>,
    pub geometry_pos: (i32, i32),
}

impl WaylandOutput {
    /// The effective scale: fractional from logical size when known, else the integer scale.
    pub fn scale(&self) -> f64 {
        match self.logical {
            Some((_, _, w, _)) if w > 0 && self.mode_width > 0 => {
                let s = f64::from(self.mode_width) / f64::from(w);
                (s * 100.0).round() / 100.0
            }
            _ => f64::from(self.integer_scale.max(1)),
        }
    }
}

#[derive(Default)]
struct State {
    outputs: Vec<WaylandOutput>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_output::WlOutput, usize> for State {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        idx: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(o) = state.outputs.get_mut(*idx) else { return };
        match event {
            wl_output::Event::Geometry { x, y, physical_width, physical_height, make, model, .. } => {
                o.geometry_pos = (x, y);
                o.width_mm = physical_width.max(0) as u32;
                o.height_mm = physical_height.max(0) as u32;
                o.make = make;
                o.model = model;
            }
            wl_output::Event::Mode { flags, width, height, refresh } => {
                if let WEnum::Value(f) = flags
                    && f.contains(wl_output::Mode::Current)
                {
                    o.mode_width = width.max(0) as u32;
                    o.mode_height = height.max(0) as u32;
                    o.refresh_mhz = refresh.max(0) as u32;
                }
            }
            wl_output::Event::Scale { factor } => o.integer_scale = factor,
            wl_output::Event::Name { name } => o.name = name,
            wl_output::Event::Description { description } => o.description = description,
            _ => {}
        }
    }
}

impl Dispatch<zxdg_output_manager_v1::ZxdgOutputManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &zxdg_output_manager_v1::ZxdgOutputManagerV1,
        _: zxdg_output_manager_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zxdg_output_v1::ZxdgOutputV1, usize> for State {
    fn event(
        state: &mut Self,
        _: &zxdg_output_v1::ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        idx: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(o) = state.outputs.get_mut(*idx) else { return };
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => {
                let (_, _, w, h) = o.logical.unwrap_or_default();
                o.logical = Some((x, y, w, h));
            }
            zxdg_output_v1::Event::LogicalSize { width, height } => {
                let (x, y, _, _) = o.logical.unwrap_or_default();
                o.logical = Some((x, y, width, height));
            }
            zxdg_output_v1::Event::Name { name } if o.name.is_empty() => o.name = name,
            _ => {}
        }
    }
}

/// Connect to `$WAYLAND_DISPLAY`, read globals and outputs, and disconnect.
pub fn probe() -> Option<WaylandProbe> {
    let conn = Connection::connect_to_env().ok()?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn).ok()?;
    let qh = queue.handle();
    let list = globals.contents().clone_list();
    let mut state = State::default();
    let mut outputs = Vec::new();
    for g in list.iter().filter(|g| g.interface == "wl_output") {
        let idx = state.outputs.len();
        state.outputs.push(WaylandOutput::default());
        outputs.push(globals.registry().bind::<wl_output::WlOutput, _, _>(g.name, g.version.min(4), &qh, idx));
    }
    queue.roundtrip(&mut state).ok()?;
    if let Ok(mgr) = globals.bind::<zxdg_output_manager_v1::ZxdgOutputManagerV1, _, _>(&qh, 1..=3, ()) {
        for (idx, out) in outputs.iter().enumerate() {
            mgr.get_xdg_output(out, &qh, idx);
        }
        queue.roundtrip(&mut state).ok()?;
    }
    Some(WaylandProbe { globals: list.into_iter().map(|g| g.interface).collect(), outputs: state.outputs })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_scale_from_logical_size() {
        let o = WaylandOutput {
            mode_width: 2880,
            integer_scale: 2,
            logical: Some((0, 0, 1920, 1200)),
            ..Default::default()
        };
        assert_eq!(o.scale(), 1.5);
        let o = WaylandOutput { mode_width: 3840, integer_scale: 2, logical: None, ..Default::default() };
        assert_eq!(o.scale(), 2.0);
    }
}
