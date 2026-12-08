fn main() {
    #[cfg(target_os = "espidf")]
    {
        embuild::espidf::sysenv::output();
    }

    // Always compile with EmbedForSoftwareRenderer so the exact same pre-rasterized
    // subset font bitmaps and rendering path are used on both the ESP32-P4 MIPI-DSI
    // RGB565 framebuffer and the desktop software-renderer simulator (PLAN.md §5).
    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedForSoftwareRenderer);

    slint_build::compile_with_config("ui/app.slint", config)
        .expect("Failed to compile ui/app.slint");

    println!("cargo:rerun-if-changed=ui/");
    println!("cargo:rerun-if-changed=assets/fonts/");
}
