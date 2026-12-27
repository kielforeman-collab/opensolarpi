#[allow(unused_imports)]
use super::*;

/// Optional local Shelly relay actuation for physical AGS dry-contact start/stop.
pub async fn dispatch_shelly_relay(endpoint: &str, turn_on: bool) -> bool {
    let base = endpoint.trim().trim_end_matches('/');
    if !base.starts_with("http://") && !base.starts_with("https://") {
        return false;
    }
    let client = crate::shared_http_client();
    let on_str = if turn_on { "true" } else { "false" };
    let url = format!("{base}/rpc/Switch.Set?id=0&on={on_str}");
    client
        .get(&url)
        .timeout(crate::LAN_TIMEOUT)
        .send()
        .await
        .map(|r| r.status().is_success())
        .unwrap_or(false)
}
/// Persistent `gpioset` holder children, one per pin (Phase 1.2,
/// audit 2.1). libgpiod v2 `gpioset` holds the line only while the
/// process lives (and blocks forever if waited on); v1 exits at
/// once and the line is released. The old `.status()` call therefore
/// either hung the caller or dropped the energized state. Now the
/// holder stays alive driving the commanded level until the next
/// dispatch for that pin replaces it. Bench-unverified on real Pi
/// hardware; GPIO writes remain default-off behind config/policy.
pub(super) fn gpio_holders(
) -> &'static std::sync::Mutex<std::collections::HashMap<u16, std::process::Child>> {
    static HOLDERS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<u16, std::process::Child>>,
    > = std::sync::OnceLock::new();
    HOLDERS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}
/// Actuates a Raspberry Pi GPIO pin via libgpiod (`gpioset`, held by
/// a persistent child) or legacy sysfs GPIO. Synchronous: callers in
/// async contexts must use [`dispatch_gpio_pin_async`].
pub fn dispatch_gpio_pin(pin_str: &str, energized: bool) -> bool {
    let Ok(pin) = pin_str.trim().parse::<u16>() else {
        return false;
    };
    let val = if energized { "1" } else { "0" };
    {
        let mut holders = gpio_holders().lock().unwrap();
        if let Some(mut prev) = holders.remove(&pin) {
            let _ = prev.kill();
            let _ = prev.wait();
        }
        match std::process::Command::new("gpioset")
            .args(["gpiochip0", &format!("{pin}={val}")])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            Ok(mut child) => {
                // Give gpioset a moment to fail fast (bad chip/pin,
                // permission) vs settle into holding the line (v2)
                // or exit cleanly after setting it (v1).
                std::thread::sleep(std::time::Duration::from_millis(50));
                match child.try_wait() {
                    Ok(None) => {
                        holders.insert(pin, child);
                        return true;
                    }
                    Ok(Some(st)) if st.success() => return true,
                    _ => {}
                }
            }
            Err(_) => {}
        }
    }
    let sysfs = format!("/sys/class/gpio/gpio{pin}/value");
    if std::path::Path::new(&sysfs).exists() {
        return std::fs::write(&sysfs, format!("{val}\n")).is_ok();
    }
    false
}
/// Phase 1.2: GPIO dispatch off the async worker.
pub async fn dispatch_gpio_pin_async(pin: String, energized: bool) -> bool {
    tokio::task::spawn_blocking(move || dispatch_gpio_pin(&pin, energized))
        .await
        .unwrap_or(false)
}
