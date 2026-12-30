//! Prints the licenses of the syntaxes and themes the preview colors text with, for
//! `scripts/notices.py`.

fn main() {
    println!("{}", two_face::acknowledgement::listing().to_md());
}
