//! Writes every picture as an SVG file into a folder, to look at.

fn main() -> std::io::Result<()> {
    let folder = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "target/art".into());
    std::fs::create_dir_all(&folder)?;
    for art in fubako_ui::art::Art::ALL {
        for (name, side) in [("large", 64.0), ("small", 16.0)] {
            if let iced::advanced::svg::Data::Bytes(bytes) = art.handle(side).data() {
                std::fs::write(format!("{folder}/{name}-{art:?}.svg"), bytes)?;
            }
        }
    }
    Ok(())
}
