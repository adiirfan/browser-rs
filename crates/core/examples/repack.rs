//! repack <out.mp4> <in>...  Turns downloaded stream pieces into one MP4.
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let inputs: Vec<&std::path::Path> = a[1..].iter().map(std::path::Path::new).collect();
    if let Err(e) = browser_core::ts_mp4::remux(&inputs, a[0].as_ref()) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
