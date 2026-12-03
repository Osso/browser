fn main() {
    println!("cargo:rerun-if-changed=frame.c");
    println!("cargo:rerun-if-changed=frame.h");
    cc::Build::new()
        .file("frame.c")
        .warnings_into_errors(true)
        .compile("frame");
    for library in ["gbm", "EGL", "GLESv2"] {
        println!("cargo:rustc-link-lib={library}");
    }
}
