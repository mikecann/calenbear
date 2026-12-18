//! Compiles the Objective-C shim and links the frameworks it uses.

fn main() {
    println!("cargo:rerun-if-changed=src/shim.m");
    cc::Build::new()
        .file("src/shim.m")
        .flag("-fobjc-arc")
        .flag("-Wall")
        .compile("calenbear_eventkit_shim");
    for framework in ["EventKit", "AppKit", "Foundation"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
