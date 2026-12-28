//! Build-time step: compile EasyList-style lists into the engine's saved
//! form, shipped in the app as `assets/adblock.dat`.
//! Usage: compile_lists <out> <list>...

use std::{env, fs, process::exit};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.len() < 2 {
        eprintln!("usage: compile_lists [--cb-dir <dir>] <out> <list>...");
        exit(2);
    }
    let mut cb_dir: Option<String> = None;
    let mut pos: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--cb-dir" && i + 1 < args.len() {
            cb_dir = Some(args[i + 1].clone());
            i += 2;
        } else {
            pos.push(args[i].clone());
            i += 1;
        }
    }
    if pos.len() < 2 {
        eprintln!("usage: compile_lists [--cb-dir <dir>] <out> <list>...");
        exit(2);
    }
    let texts: Vec<String> = pos[1..]
        .iter()
        .map(|p| fs::read_to_string(p).unwrap_or_else(|e| panic!("{p}: {e}")))
        .collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let bytes = jellyblock::compile(&refs);
    fs::write(&pos[0], &bytes).unwrap_or_else(|e| panic!("{}: {e}", pos[0]));
    println!("compile_lists: {} lists -> {} ({} KB)", refs.len(), pos[0], bytes.len() / 1024);

    #[cfg(feature = "content-blocking")]
    if let Some(dir) = cb_dir {
        let chunks = jellyblock::compile_content_blocking(&refs);
        let _ = fs::create_dir_all(&dir);
        for (idx, json) in chunks.iter().enumerate() {
            let p = format!("{dir}/adblock_cb_{idx}.json");
            fs::write(&p, json).unwrap_or_else(|e| panic!("{p}: {e}"));
            println!("compile_lists: wrote {p} ({} KB)", json.len() / 1024);
        }
    }
}
