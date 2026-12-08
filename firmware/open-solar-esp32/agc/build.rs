fn main() {
    // ESP-IDF build environment (sets up include paths, link args —
    // including the `--ldproxy-linker` arg ldproxy needs — and sdkconfig).
    // Without this call the link step fails: rustc invokes ldproxy with
    // no `--ldproxy-linker` argument and ldproxy panics.
    embuild::espidf::sysenv::output();
}
