//! The program draws SVGs in processes of its own, which it starts as is done here.

use std::fs::File;
use std::process::Command;

use fubako_core::thumbs;

#[test]
fn the_program_draws_what_comes_in() {
    let folder = tempfile::tempdir().unwrap();
    let (input, output) = (folder.path().join("a.svg"), folder.path().join("out"));
    let draw = |svg: &str| {
        std::fs::write(&input, svg).unwrap();
        Command::new(env!("CARGO_BIN_EXE_fubako"))
            .args([thumbs::DRAW, "16"])
            .arg(&output)
            .stdin(File::open(&input).unwrap())
            .status()
            .unwrap()
    };
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10">
        <rect width="20" height="10" fill="#f00"/></svg>"##;
    assert!(draw(svg).success());
    let made = std::fs::read(&output).unwrap();
    assert_eq!(made[..8], [16, 0, 0, 0, 8, 0, 0, 0]);
    assert_eq!(made.len(), 8 + 16 * 8 * 4);
    assert_eq!(made[8..12], [255, 0, 0, 255]);
    assert!(!draw("no drawing").success());
}
