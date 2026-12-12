//! Saving a window screenshot as PNG (used by `hikari-shell --preview --screenshot`).

use std::path::Path;

pub fn save(shot: &iced::window::Screenshot, path: &Path) -> std::io::Result<()> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, shot.size.width, shot.size.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(std::io::Error::other)?;
    writer.write_image_data(&shot.rgba).map_err(std::io::Error::other)?;
    writer.finish().map_err(std::io::Error::other)
}
