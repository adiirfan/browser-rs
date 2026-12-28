fn main() {
    println!("cargo:rerun-if-changed=csrc/hb_bridge.h");
    println!("cargo:rerun-if-changed=csrc/metal_renderer.m");
    println!("cargo:rerun-if-changed=csrc/ios_host.m");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("ios") {
        return;
    }

    cc::Build::new()
        .file("csrc/metal_renderer.m")
        .file("csrc/ios_host.m")
        .include("csrc")
        .flag("-fobjc-arc")
        .flag("-fmodules")
        .flag("-Wno-deprecated-declarations")
        .compile("hb_ios_host");

    // Lets the parts of the video downloader find each other; it is loaded later, by hand
    println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/Frameworks");

    for fw in [
        "UIKit",
        "Foundation",
        "WebKit",
        "Metal",
        "QuartzCore",
        "CoreGraphics",
        "AVFoundation",
        "MediaPlayer",
        "Security",
        "UniformTypeIdentifiers",
    ] {
        println!("cargo:rustc-link-lib=framework={fw}");
    }
}
