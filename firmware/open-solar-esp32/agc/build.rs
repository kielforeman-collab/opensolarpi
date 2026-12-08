fn main() {
    // ESP-IDF build environment (sets up include paths, link args —
    // including the `--ldproxy-linker` arg ldproxy needs — and sdkconfig).
    // Without this call the link step fails: rustc invokes ldproxy with
    // no `--ldproxy-linker` argument and ldproxy panics.
    //
    // ESP targets only, decided at run time from TARGET: the host build
    // renders screens to PPM files and has no IDF to configure. (A `cfg`
    // would not work here — build scripts compile for the host, so
    // `cfg(target_os)` is always the host OS.)
    if std::env::var("TARGET")
        .map(|t| t.contains("espidf"))
        .unwrap_or(false)
    {
        embuild::espidf::sysenv::output();
    }
}
