fn main() {
    println!("cargo:rerun-if-changed=native/iris_enc.c");
    cc::Build::new()
        .file("native/iris_enc.c")
        .flag_if_supported("-std=c11")
        .flag_if_supported("-Wall")
        .flag_if_supported("-Wextra")
        .opt_level(2)
        .compile("iris_enc");
}
