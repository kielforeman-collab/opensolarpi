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
/// Kill and reap every persistent `gpioset` holder
/// (audit-verification §3.7#3). Called on daemon shutdown so the
/// holders are not orphaned holding GPIO lines after SIGTERM.
/// Idempotent; a later dispatch simply spawns a fresh holder.
pub fn shutdown_gpio_holders() {
    let mut holders = gpio_holders().lock().unwrap_or_else(|e| e.into_inner());
    for (_, mut child) in holders.drain() {
        let _ = child.kill();
        let _ = child.wait();
    }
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
        if let Ok(mut child) = std::process::Command::new("gpioset")
            .args(["gpiochip0", &format!("{pin}={val}")])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            // Poll for a slow failure (bad chip/pin, permission)
            // vs settling into holding the line (v2) or exiting
            // cleanly after setting it (v1). A single 50 ms
            // try_wait treated slower failures as success until
            // the next pin toggle (§3.7#3); 250 ms of polling on
            // the blocking pool covers realistic gpioset startup.
            // A holder still alive after the window is success.
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(250);
            loop {
                match child.try_wait() {
                    Ok(None) if std::time::Instant::now() < deadline => {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    Ok(None) => {
                        holders.insert(pin, child);
                        return true;
                    }
                    Ok(Some(st)) if st.success() => return true,
                    _ => break,
                }
            }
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
