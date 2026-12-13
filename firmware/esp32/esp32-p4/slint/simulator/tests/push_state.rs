//! Host harness for the slint variant's view mapping + renders.
//!
//! `push_state` is the one place gateway state becomes screen text:
//! staleness dashes, the generator lock banner, MQTT/OTA settings
//! mirroring, brand labels. Before this file it only ever ran inside
//! the simulator binary (assertions inline in `main`) and the ESP
//! firmware — never under `cargo test`.
//!
//! One test function drives a real headless Slint window because
//! `slint::platform::set_platform` may be called only once per
//! process; each integration-test file is its own process, so this
//! does not collide with the simulator binary's deadlock test.
//!
//! Renders are asserted structurally (non-blank, screens/themes/
//! drawer actually differ), not byte-compared: the platform clock
//! drives animations, so PNG bytes are nondeterministic between runs
//! (noted in PR #106). The simulator binary remains the tool for
//! eyeballing actual screenshots.

use std::rc::Rc;
use std::time::Instant;

use open_solar_esp32_model as m;
use open_solar_esp32_slint::ui_glue::push_state;
use open_solar_esp32_slint::{MainWindow, Model};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType, Rgb565Pixel};
use slint::platform::{Platform, WindowAdapter};
use slint::ComponentHandle;

struct TestPlatform {
    window: Rc<MinimalSoftwareWindow>,
    start: Instant,
}

impl Platform for TestPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
    fn duration_since_start(&self) -> core::time::Duration {
        self.start.elapsed()
    }
}

/// Render `state` at 1280x800 and return the RGB565 framebuffer.
fn render(ui: &MainWindow, window: &MinimalSoftwareWindow, state: &m::SystemState) -> Vec<u16> {
    push_state(ui, state);
    window.set_size(slint::PhysicalSize::new(1280, 800));
    slint::platform::update_timers_and_animations();
    window.request_redraw();
    let mut fb = vec![Rgb565Pixel(0); 1280 * 800];
    window.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1280);
    });
    fb.iter().map(|p| p.0).collect()
}

fn distinct_colours(fb: &[u16]) -> usize {
    let mut seen = std::collections::HashSet::new();
    for px in fb.iter().step_by(7) {
        seen.insert(*px);
    }
    seen.len()
}

fn differing_pixels(a: &[u16], b: &[u16]) -> usize {
    a.iter().zip(b).filter(|(x, y)| x != y).count()
}

#[test]
fn push_state_maps_state_honestly_and_renders_every_screen() {
    let platform = TestPlatform {
        window: MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer),
        start: Instant::now(),
    };
    let window = platform.window.clone();
    slint::platform::set_platform(Box::new(platform)).unwrap();
    let ui = MainWindow::new().unwrap();
    let model = ui.global::<Model>();

    // --- live sample state maps to real values ---
    let mut s = m::sample_state();
    s.now_ms = 10_000;
    s.mark_all_live();
    push_state(&ui, &s);
    assert!(!model.get_stale(), "fresh polls are not stale");
    assert_ne!(model.get_solar_kw().as_str(), "—");
    assert_ne!(model.get_batt_soc().as_str(), "—");
    assert!(model.get_crow_solar_kw().ends_with(" KW"));
    assert!(
        model.get_ota_version().contains("slint-p4"),
        "OTA tab names this variant: {}",
        model.get_ota_version()
    );
    // Generator controls stay locked until the link is verified,
    // even with fresh readings (PLAN.md §7).
    assert!(model.get_gen_locked());
    assert!(!model.get_gen_lock_banner().is_empty());

    // --- stale state: honest dashes everywhere, never frozen numbers ---
    let mut stale = m::sample_state();
    stale.demo_mode = false;
    stale.now_ms = 60_000;
    stale.inverter_ts_ms = None;
    stale.packs_ts_ms = None;
    stale.modbus_link_live = false;
    push_state(&ui, &stale);
    assert!(model.get_stale());
    assert_eq!(model.get_solar_kw().as_str(), "—");
    assert_eq!(model.get_batt_soc().as_str(), "—");
    assert_eq!(model.get_load_kw().as_str(), "—");
    assert_eq!(model.get_gen_kw().as_str(), "—");
    assert_eq!(model.get_crow_solar_kw().as_str(), "— KW");
    assert_eq!(model.get_crow_batt_kw().as_str(), "— KW");
    assert_eq!(model.get_batt_soc_num(), 0.0);
    assert!(!model.get_grid_on(), "grid state is not shown stale");
    assert!(model.get_gen_locked());
    // History chart empties instead of fabricating a day.
    assert!(model.get_crow_hist_solar().is_empty());
    assert_eq!(model.get_crow_hist_solar_leg().as_str(), "SOLAR — KWH");

    // --- one domain stale, the other live: only that domain dashes ---
    let mut half = m::sample_state();
    half.demo_mode = false;
    half.now_ms = 60_000;
    half.inverter_ts_ms = Some(60_000);
    half.packs_ts_ms = None;
    push_state(&ui, &half);
    assert_ne!(model.get_solar_kw().as_str(), "—", "inverter domain live");
    assert_eq!(model.get_batt_soc().as_str(), "—", "pack domain stale");

    // --- brand rows: corrupt keys fall back, labels fit ---
    let mut brands = m::sample_state();
    brands.inverter_brand = "not-a-brand".to_string();
    brands.battery_brand = String::new();
    push_state(&ui, &brands);
    assert!(
        model.get_inverter_brand().contains("RUIXU"),
        "corrupt inverter key falls back: {}",
        model.get_inverter_brand()
    );
    assert!(model.get_inverter_brand().chars().count() <= 28);
    assert!(model.get_battery_brand().chars().count() <= 28);
    // Drawer rows: tag on the kind line, name fitted alone so it
    // clears the chevron — even for a long brand name.
    brands.battery_brand = "eg4".to_string();
    push_state(&ui, &brands);
    assert_eq!(
        model.get_drawer_battery_kind().as_str(),
        "BATTERY - VIA INVERTER"
    );
    assert!(
        model.get_drawer_battery_name().chars().count() <= 23,
        "drawer name fits: {}",
        model.get_drawer_battery_name()
    );
    assert!(model.get_drawer_inverter_kind().starts_with("INVERTER - "));
    assert!(model.get_drawer_inverter_name().chars().count() <= 23);

    // --- MQTT settings mirror, password masked by default ---
    let mut mqtt = m::sample_state();
    mqtt.mqtt.enabled = true;
    mqtt.mqtt.host = "pi.lan".to_string();
    mqtt.mqtt.password = "secretpw".to_string();
    mqtt.mqtt.show_password = false;
    push_state(&ui, &mqtt);
    assert!(model.get_mqtt_enabled());
    assert_eq!(model.get_mqtt_host().as_str(), "pi.lan");
    assert_eq!(
        model.get_mqtt_pass().as_str(),
        "********",
        "password display never leaks length or content"
    );
    mqtt.mqtt.show_password = true;
    push_state(&ui, &mqtt);
    assert_eq!(model.get_mqtt_pass().as_str(), "secretpw");
    // Editing the password field masks the edit buffer too.
    mqtt.mqtt.show_password = false;
    mqtt.mqtt.begin_edit(3);
    push_state(&ui, &mqtt);
    assert!(model.get_mqtt_editing());
    assert_eq!(model.get_mqtt_edit_label().as_str(), "PASSWORD");
    assert!(
        model.get_mqtt_edit_value().chars().all(|c| c == '*'),
        "edit buffer masked: {}",
        model.get_mqtt_edit_value()
    );

    // --- OTA mirror: install only for verified newer ---
    let mut ota = m::sample_state();
    ota.ota.status = m::ota::OtaState::Idle;
    push_state(&ui, &ota);
    assert!(!model.get_ota_can_install());
    assert!(!model.get_ota_busy());
    assert_eq!(model.get_ota_percent(), -1);
    ota.ota.status = m::ota::OtaState::Available {
        version: m::ota::Version::new(9, 9, 9),
    };
    push_state(&ui, &ota);
    assert!(model.get_ota_can_install());
    assert!(model.get_ota_status().contains("9.9.9"));
    ota.ota.status = m::ota::OtaState::Downloading { percent: 42 };
    push_state(&ui, &ota);
    assert!(!model.get_ota_can_install(), "no re-install mid-download");
    assert!(model.get_ota_busy());
    assert_eq!(model.get_ota_percent(), 42);
    ota.ota.status = m::ota::OtaState::UpToDate;
    ota.ota.available_version = Some(m::ota::Version::new(0, 0, 1));
    push_state(&ui, &ota);
    assert!(!model.get_ota_can_install(), "no downgrade path");
    assert!(model.get_ota_status().contains("No downgrade"));

    // --- network mirror ---
    let mut net = m::sample_state();
    net.net.dhcp = false;
    net.current_ip = Some([192, 168, 1, 50]);
    net.link_up = true;
    push_state(&ui, &net);
    assert!(!model.get_dhcp());
    assert_eq!(model.get_current_ip().as_str(), "192.168.1.50 (static)");
    assert!(model.get_link().contains("Connected"));
    net.current_ip = None;
    net.link_up = false;
    push_state(&ui, &net);
    assert_eq!(model.get_current_ip().as_str(), "—");
    assert!(model.get_link().contains("Disconnected"));

    // --- renders: every Crow screen + classic screens, all themes ---
    let mut base = m::sample_state();
    base.now_ms = 10_000;
    base.mark_all_live();
    base.small_layout = false;
    base.compact_layout = false;

    let mut crow_frames = Vec::new();
    for screen in [
        m::CrowScreen::Flow,
        m::CrowScreen::Charging,
        m::CrowScreen::Battery,
        m::CrowScreen::History,
        m::CrowScreen::Generator,
    ] {
        let mut st = base.clone();
        st.crow_mode = true;
        st.crow_screen = screen;
        st.crow_drawer_open = false;
        st.light_theme = true;
        st.eink_theme = false;
        let fb = render(&ui, &window, &st);
        assert_eq!(fb.len(), 1280 * 800);
        assert!(
            distinct_colours(&fb) > 8,
            "{screen:?} render looks blank ({} colours)",
            distinct_colours(&fb)
        );
        crow_frames.push(fb);
    }
    // Screens actually differ from each other.
    for i in 1..crow_frames.len() {
        assert!(
            differing_pixels(&crow_frames[0], &crow_frames[i]) > 10_000,
            "crow screen {i} renders identically to Flow"
        );
    }

    // Themes differ; drawer open differs from closed.
    let mut flow = base.clone();
    flow.crow_mode = true;
    flow.crow_screen = m::CrowScreen::Flow;
    flow.light_theme = true;
    flow.eink_theme = false;
    let light = render(&ui, &window, &flow);
    flow.light_theme = false;
    let dark = render(&ui, &window, &flow);
    assert!(differing_pixels(&light, &dark) > 100_000, "light vs dark");
    flow.light_theme = true;
    flow.eink_theme = true;
    let eink = render(&ui, &window, &flow);
    assert!(differing_pixels(&light, &eink) > 10_000, "light vs e-ink");
    flow.eink_theme = false;
    flow.crow_drawer_open = true;
    let drawer = render(&ui, &window, &flow);
    assert!(
        differing_pixels(&light, &drawer) > 10_000,
        "drawer overlay must change the frame"
    );

    // Classic screens render non-blank too.
    for screen in [
        m::Screen::PowerFlow,
        m::Screen::Battery,
        m::Screen::Solar,
        m::Screen::Generator,
        m::Screen::HomeLoad,
        m::Screen::Settings,
    ] {
        let mut st = base.clone();
        st.crow_mode = false;
        st.screen = screen;
        st.light_theme = false;
        let fb = render(&ui, &window, &st);
        assert!(
            distinct_colours(&fb) > 8,
            "classic {screen:?} render looks blank"
        );
    }

    // Stale render differs from live (dashes + badge, not frozen data).
    let stale_fb = render(&ui, &window, &stale);
    assert!(differing_pixels(&light, &stale_fb) > 1_000);
}

/// Regression guard (PR #104): no bottom tab bar on embedded panels —
/// navigation is hamburger-drawer only, and every Crow destination
/// is reachable from the drawer. Structural source check, matching
/// how the bar was removed (the `CrowTabBar` component is gone).
#[test]
fn no_bottom_tab_bar_and_drawer_reaches_everything() {
    let ui_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui");
    let mut all = String::new();
    for entry in std::fs::read_dir(&ui_dir).expect("ui dir") {
        let path = entry.expect("ui entry").path();
        if path.extension().is_some_and(|e| e == "slint") {
            all.push_str(&std::fs::read_to_string(&path).expect("read slint file"));
        }
    }
    assert!(
        !all.contains("TabBar"),
        "bottom tab bar component must not return to embedded panels"
    );
    // Every Crow screen is a drawer destination, plus classic UI and
    // MQTT settings.
    for idx in 0..5 {
        assert!(
            all.contains(&format!("Model.crow_navigate({idx})")),
            "drawer must reach crow screen {idx}"
        );
    }
    assert!(
        all.contains("Model.crow_set_mode(false)"),
        "drawer: classic UI"
    );
    assert!(
        all.contains("Model.crow_open_mqtt()"),
        "drawer: MQTT settings"
    );
    assert!(
        all.contains("Model.crow_toggle_drawer()"),
        "hamburger toggles drawer"
    );
    for label in [
        "FLOW",
        "CHARGING",
        "BATTERY DETAIL",
        "BATTERY HISTORY",
        "GENERATOR",
        "CLASSIC UI",
        "MQTT SETTINGS",
    ] {
        assert!(all.contains(label), "drawer label {label} present");
    }
}
