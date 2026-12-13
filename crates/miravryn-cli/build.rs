fn main() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        // The derived CLI command builder can exceed the default 1 MiB stack in debug builds.
        println!("cargo:rustc-link-arg-bin=miravryn=/STACK:4194304");
    }
}
