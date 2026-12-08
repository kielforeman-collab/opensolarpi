fn main() {
    // ESP-IDF build environment (sets up include paths, link args —
    // including the `--ldproxy-linker` arg ldproxy needs — and sdkconfig).
    // Without this call the link step fails: rustc invokes ldproxy with
    // no `--ldproxy-linker` argument and ldproxy panics.
    //
    // ESP target only: the host build renders screens to PPM files and
    // has no IDF to configure, and `embuild::espidf` is cfg'd out for
    // host targets. (`cfg` here is evaluated against the *target*.)
    #[cfg(target_os = "espidf")]
    embuild::espidf::sysenv::output();
}
