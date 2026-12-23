fn main() {
    println!("cargo:rerun-if-changed=native/iris_enc.c");
    println!("cargo:rerun-if-changed=native/audio_enc.c");
    println!("cargo:rerun-if-changed=native/beauty.c");
    cc::Build::new()
        .file("native/iris_enc.c")
        .file("native/audio_enc.c")
        .file("native/beauty.c")
        .flag_if_supported("-std=c11")
        .flag_if_supported("-Wall")
        .flag_if_supported("-Wextra")
        .opt_level(2)
        .compile("iris_enc");
    println!("cargo:rustc-link-lib=pulse-simple");
    println!("cargo:rustc-link-lib=pulse");
    println!("cargo:rustc-link-lib=fdk-aac");
    println!("cargo:rustc-link-lib=turbojpeg");
}
