fn main() {
    // ESP-IDF build environment (sets up include paths, link args,
    // sdkconfig) — ESP target only. The host build (the simulator
    // depends on this package's lib) has no IDF sysroot and must not
    // call it; the Slint compile below is target-independent.
    if std::env::var("TARGET")
        .map(|t| t.contains("espidf"))
        .unwrap_or(false)
    {
        embuild::espidf::sysenv::output();
    }

    // Compile the shared Slint UI (same files the desktop simulator uses)
    // into Rust code, with resources embedded for the software renderer.
    slint_build::compile_with_config(
        "ui/main.slint",
        slint_build::CompilerConfiguration::new()
            .embed_resources(slint_build::EmbedResourcesKind::EmbedForSoftwareRenderer),
    )
    .unwrap();
}
