fn main() {
    // ESP-IDF build environment (sets up include paths, link args, sdkconfig).
    embuild::espidf::sysenv::output();

    // Compile the shared Slint UI (same files the desktop simulator uses)
    // into Rust code, with resources embedded for the software renderer.
    slint_build::compile_with_config(
        "ui/main.slint",
        slint_build::CompilerConfiguration::new()
            .embed_resources(slint_build::EmbedResourcesKind::EmbedForSoftwareRenderer),
    )
    .unwrap();
}
