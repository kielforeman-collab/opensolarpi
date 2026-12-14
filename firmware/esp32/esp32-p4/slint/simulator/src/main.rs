//! Headless simulator: renders the shared Slint UI (same `.slint` files
//! the firmware uses, same `ui_glue` from the firmware's lib — one copy,
//! not a second one) to PNG screenshots, so the six screens can be
//! verified at 1280x800 and 640x480 without hardware.
//!
//! Usage:
//!   cargo run --release [-- --out DIR] [--all | --screen N] [--small] [--light]
//!   cargo run --release [-- --out DIR] --live
//!   cargo run --release [-- --out DIR] [--inverter KEY] [--battery KEY]
//! `--inverter`/`--battery` pick the demo brands (registry keys, e.g.
//! deye for SUNON 12); the demo day, strings and detail rows follow
//! the selection, exactly as cycling the picker in demo mode does.
//! Defaults: --all into `out/` next to this binary's crate dir.
//! Renders every screen at 1280x800 dark, every screen at 640x480 dark,
//! the flow screen in light mode, plus interaction shots (menu open,
//! settings with DHCP off and the keypad typing).
//!
//! `--live` renders the gateway's two host fixtures instead of the demo
//! day — a documented-brand install (Sigenergy inverter + SOK packs,
//! values flow) and the reference RUiXU install (probes answer, nothing
//! decodes, every reading "—") — through the same Slint UI the firmware
//! uses. It proves the live path shows real values where mapped and
//! "—" where not, with no sample numbers anywhere.

use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use open_solar_esp32_model as m;
use open_solar_esp32_slint::actions::{self, PanelFlags};
use open_solar_esp32_slint::ui_glue::{push_state, tick_ui, wire_callbacks, UiActions};
use open_solar_esp32_slint::{MainWindow, Model};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType, Rgb565Pixel};
use slint::platform::{Platform, WindowAdapter};
use slint::ComponentHandle;

/// Minimal headless platform (same shape as the firmware's `EspPlatform`).
struct SimPlatform {
    window: Rc<MinimalSoftwareWindow>,
    start: Instant,
}

impl SimPlatform {
    fn new() -> Self {
        Self {
            window: MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer),
            start: Instant::now(),
        }
    }
}

impl Platform for SimPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
    fn duration_since_start(&self) -> core::time::Duration {
        self.start.elapsed()
    }
}

/// Actions for the simulator — the same shared transitions as the
/// firmware (`actions` module), minus NVS/Modbus. The only
/// simulator-specific behaviour is the generator gate logging and
/// the OTA CHECK/INSTALL stubs (no daemon to ask).
struct Sim {
    panel: Mutex<Panel>,
}

struct Panel {
    state: m::SystemState,
    flags: PanelFlags,
}

impl Sim {
    fn new(state: m::SystemState) -> Self {
        Self {
            panel: Mutex::new(Panel {
                state,
                flags: PanelFlags::default(),
            }),
        }
    }
    fn with_state(&self, f: impl FnOnce(&mut m::SystemState)) {
        f(&mut self.panel.lock().unwrap().state);
    }
    fn snapshot(&self) -> m::SystemState {
        self.panel.lock().unwrap().state.clone()
    }
    fn set_menu_open(&self, open: bool) {
        self.panel.lock().unwrap().flags.menu_open = open;
    }
    fn act(&self, f: impl FnOnce(&mut m::SystemState, &mut PanelFlags)) {
        let mut g = self.panel.lock().unwrap();
        let Panel { state, flags } = &mut *g;
        f(state, flags);
    }
}

impl UiActions for Sim {
    fn navigate(&self, screen: i32) {
        self.act(|s, f| actions::navigate(s, f, screen));
    }
    fn toggle_theme(&self) {
        self.act(actions::toggle_theme);
    }
    fn toggle_sound(&self) {
        self.act(actions::toggle_sound);
    }
    fn toggle_menu(&self) {
        self.act(actions::toggle_menu);
    }
    fn toggle_dhcp(&self) {
        self.act(actions::toggle_dhcp);
    }
    fn cycle_inverter_brand(&self) {
        self.act(actions::cycle_inverter_brand);
    }
    fn cycle_battery_brand(&self) {
        self.act(actions::cycle_battery_brand);
    }
    fn keypad_press(&self, key: slint::SharedString) {
        self.act(|s, f| actions::keypad_press(s, f, key.as_str()));
    }
    fn next_field(&self) {
        self.act(actions::next_field);
    }
    fn select_field(&self, field: i32) {
        self.act(|s, f| actions::select_field(s, f, field));
    }
    fn set_start_soc(&self, v: i32) {
        self.act(|s, f| actions::set_start_soc(s, f, v));
    }
    fn set_stop_soc(&self, v: i32) {
        self.act(|s, f| actions::set_stop_soc(s, f, v));
    }
    fn set_min_run(&self, v: i32) {
        self.act(|s, f| actions::set_min_run(s, f, v));
    }
    fn gen_start(&self) {
        // Locked while unverified (PLAN.md §7): refuse through the same
        // safety gate the firmware uses, and log the lock reason.
        let (link_live, inv_stale) = {
            let g = self.panel.lock().unwrap();
            (g.state.modbus_link_live, g.state.inverter_is_stale())
        };
        match m::safety::authorize_gen_command(m::safety::GenCommand::Start, link_live, inv_stale) {
            Ok(_) => eprintln!("sim: generator start requested"),
            Err(reason) => eprintln!("sim: generator start refused — {}", reason.banner()),
        }
    }
    fn gen_stop(&self) {
        let (link_live, inv_stale) = {
            let g = self.panel.lock().unwrap();
            (g.state.modbus_link_live, g.state.inverter_is_stale())
        };
        match m::safety::authorize_gen_command(m::safety::GenCommand::Stop, link_live, inv_stale) {
            Ok(_) => eprintln!("sim: generator stop requested"),
            Err(reason) => eprintln!("sim: generator stop refused — {}", reason.banner()),
        }
    }
    fn crow_navigate(&self, screen: i32) {
        self.act(|s, f| actions::crow_navigate(s, f, screen));
    }
    fn crow_toggle_drawer(&self) {
        self.act(actions::crow_toggle_drawer);
    }
    fn crow_set_theme(&self, theme: i32) {
        self.act(|s, f| actions::crow_set_theme(s, f, theme));
    }
    fn crow_battery_page(&self, page: i32) {
        self.act(|s, f| actions::crow_battery_page(s, f, page));
    }
    fn crow_detail_page(&self, delta: i32) {
        self.act(|s, f| actions::crow_detail_page(s, f, delta));
    }
    fn crow_set_mode(&self, crow: bool) {
        self.act(|s, f| actions::crow_set_mode(s, f, crow));
    }
    fn settings_tab_select(&self, tab: i32) {
        self.act(|s, f| actions::settings_tab_select(s, f, tab));
    }
    fn mqtt_toggle(&self) {
        self.act(actions::mqtt_toggle);
    }
    fn mqtt_select_field(&self, field: i32) {
        self.act(|s, f| actions::mqtt_select_field(s, f, field));
    }
    fn mqtt_key(&self, key: slint::SharedString) {
        self.act(|s, f| actions::mqtt_key(s, f, key.as_str()));
    }
    fn mqtt_next_field(&self) {
        self.act(actions::mqtt_next_field);
    }
    fn mqtt_done(&self) {
        self.act(actions::mqtt_done);
    }
    fn mqtt_cancel(&self) {
        self.act(actions::mqtt_cancel);
    }
    fn mqtt_toggle_show_pass(&self) {
        self.act(actions::mqtt_toggle_show_pass);
    }
    fn mqtt_toggle_shift(&self) {
        self.act(actions::mqtt_toggle_shift);
    }
    fn mqtt_toggle_symbols(&self) {
        self.act(actions::mqtt_toggle_symbols);
    }
    fn crow_open_mqtt(&self) {
        self.act(actions::crow_open_mqtt);
    }
    fn ota_select_host(&self) {
        self.act(actions::ota_select_host);
    }
    fn ota_key(&self, key: slint::SharedString) {
        self.act(|s, f| actions::ota_key(s, f, key.as_str()));
    }
    fn ota_done(&self) {
        self.act(actions::ota_done);
    }
    fn ota_cancel(&self) {
        self.act(actions::ota_cancel);
    }
    fn ota_check(&self) {
        // Simulator stub: no daemon to ask. Mirror the firmware's
        // honest states — no host is NoHostConfigured, a set host
        // fails plainly instead of faking an available update.
        self.with_state(|s| {
            s.ota.cancel_edit();
            s.ota.status = match m::ota::on_check_requested(&s.ota.status, &s.ota.host) {
                Some(m::ota::OtaState::Checking) => m::ota::OtaState::Failed {
                    reason: "Simulator: no daemon connection — CHECK runs on the panel."
                        .to_string(),
                },
                Some(next) => next,
                None => s.ota.status.clone(),
            };
        });
    }
    fn ota_install(&self) {
        self.with_state(|s| {
            s.ota.status = m::ota::OtaState::Failed {
                reason: "Simulator: INSTALL runs on the panel, not here.".to_string(),
            };
        });
    }
}

fn rgb565_to_rgb8(px: Rgb565Pixel) -> [u8; 3] {
    let v = px.0;
    let r = ((v >> 11) & 0x1F) as u8;
    let g = ((v >> 5) & 0x3F) as u8;
    let b = (v & 0x1F) as u8;
    [
        (r << 3) | (r >> 2),
        (g << 2) | (g >> 4),
        (b << 3) | (b >> 2),
    ]
}

/// Render the current state to a PNG at (w, h).
fn render(
    ui: &MainWindow,
    window: &MinimalSoftwareWindow,
    state: &m::SystemState,
    w: usize,
    h: usize,
    path: &str,
) {
    push_state(ui, state);
    window.set_size(slint::PhysicalSize::new(w as u32, h as u32));
    tick_ui(ui, state);
    slint::platform::update_timers_and_animations();
    window.request_redraw();
    let mut fb = vec![Rgb565Pixel(0); w * h];
    window.draw_if_needed(|renderer| {
        renderer.render(&mut fb, w);
    });
    let mut img = image::RgbImage::new(w as u32, h as u32);
    for (i, px) in fb.iter().enumerate() {
        let [r, g, b] = rgb565_to_rgb8(*px);
        img.put_pixel((i % w) as u32, (i / w) as u32, image::Rgb([r, g, b]));
    }
    img.save(path).expect("save PNG");
    println!("wrote {} ({}x{})", path, w, h);
}

fn screen_name(screen: m::Screen) -> &'static str {
    match screen {
        m::Screen::PowerFlow => "flow",
        m::Screen::Battery => "battery",
        m::Screen::Solar => "solar",
        m::Screen::Generator => "generator",
        m::Screen::HomeLoad => "load",
        m::Screen::Settings => "settings",
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut out_dir = std::env::current_dir().unwrap().join("out");
    let mut only_screen: Option<i32> = None;
    let mut small_only = false;
    let mut light_only = false;
    let mut live = false;
    let mut demo_inverter: Option<String> = None;
    let mut demo_battery: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--out" => {
                i += 1;
                out_dir = args[i].clone().into();
            }
            "--screen" => {
                i += 1;
                only_screen = Some(args[i].parse().expect("--screen N"));
            }
            "--small" => small_only = true,
            "--light" => light_only = true,
            "--live" => live = true,
            "--inverter" => {
                i += 1;
                demo_inverter = Some(args[i].clone());
            }
            "--battery" => {
                i += 1;
                demo_battery = Some(args[i].clone());
            }
            _ => {}
        }
        i += 1;
    }
    std::fs::create_dir_all(&out_dir).expect("create out dir");

    let platform = SimPlatform::new();
    let window = platform.window.clone();
    slint::platform::set_platform(Box::new(platform)).unwrap();
    let ui = MainWindow::new().unwrap();
    let demo_sel = open_solar_esp32_common::selection::BrandSelection::from_keys(
        demo_inverter.as_deref(),
        demo_battery.as_deref(),
    );
    let mut demo_state = open_solar_esp32_common::demo::sample_state_for(&demo_sel);
    open_solar_esp32_common::demo::tick_demo(&mut demo_state, 120.0);
    let sim = Arc::new(Sim::new(demo_state));
    wire_callbacks(&ui, sim.clone());

    if live {
        // Live-data pass: the gateway's two host fixtures through the
        // same Slint UI the firmware uses — classic Flow/Battery/
        // Generator/HomeLoad (dark, 1280x800) + Crow Flow/Battery/
        // History/Generator (light, 1280x800). No demo data anywhere:
        // the fixtures come from `common::gateway::fixture_live_state`,
        // the same fake transport the host tests use. The demo renders
        // below are skipped — run without --live for those.
        let fixtures = [
            (
                "live-sigenergy-sok",
                open_solar_esp32_common::gateway::fixture_live_state(
                    "sigenergy",
                    "sok",
                    247,
                    2,
                    120_000,
                ),
            ),
            (
                "live-ruixu",
                open_solar_esp32_common::gateway::fixture_live_state(
                    "ruixu", "ruixu", 1, 2, 120_000,
                ),
            ),
        ];
        for (prefix, fixture) in fixtures {
            for screen in [
                m::Screen::PowerFlow,
                m::Screen::Battery,
                m::Screen::Generator,
                m::Screen::HomeLoad,
            ] {
                sim.with_state(|s| {
                    *s = fixture.clone();
                    s.crow_mode = false;
                    s.screen = screen;
                    s.small_layout = false;
                    s.light_theme = false;
                });
                let state = sim.snapshot();
                let path = out_dir.join(format!(
                    "{}-{}-1280x800-dark.png",
                    prefix,
                    screen_name(screen)
                ));
                render(&ui, &window, &state, 1280, 800, path.to_str().unwrap());
            }
            for (screen, name) in [
                (m::CrowScreen::Flow, "crow-flow"),
                (m::CrowScreen::Battery, "crow-battery"),
                (m::CrowScreen::History, "crow-history"),
                (m::CrowScreen::Generator, "crow-generator"),
            ] {
                sim.with_state(|s| {
                    *s = fixture.clone();
                    s.crow_mode = true;
                    s.crow_screen = screen;
                    s.crow_drawer_open = false;
                    s.crow_battery_page = 0;
                    s.small_layout = false;
                    s.light_theme = true;
                    s.eink_theme = false;
                });
                let state = sim.snapshot();
                let path = out_dir.join(format!("{}-{}-1280x800-light.png", prefix, name));
                render(&ui, &window, &state, 1280, 800, path.to_str().unwrap());
            }
        }
        println!("done — live screenshots in {}", out_dir.display());
        return;
    }

    let screens: Vec<m::Screen> = match only_screen {
        Some(n) => vec![m::Screen::from_index(n)],
        None => vec![
            m::Screen::PowerFlow,
            m::Screen::Battery,
            m::Screen::Solar,
            m::Screen::Generator,
            m::Screen::HomeLoad,
            m::Screen::Settings,
        ],
    };

    // --- primary: every screen, 1280x800 dark ---
    if !small_only && !light_only {
        for &screen in &screens {
            sim.with_state(|s| {
                s.crow_mode = false;
                s.screen = screen;
                s.small_layout = false;
                s.light_theme = false;
            });
            let state = sim.snapshot();
            let path = out_dir.join(format!("{}-1280x800-dark.png", screen_name(screen)));
            render(&ui, &window, &state, 1280, 800, path.to_str().unwrap());
        }
    }

    // --- small layout: every screen, 640x480 dark ---
    if !light_only {
        for &screen in &screens {
            sim.with_state(|s| {
                s.crow_mode = false;
                s.screen = screen;
                s.small_layout = true;
                s.light_theme = false;
            });
            let state = sim.snapshot();
            let path = out_dir.join(format!("{}-640x480-dark.png", screen_name(screen)));
            render(&ui, &window, &state, 640, 480, path.to_str().unwrap());
        }
    }

    // --- light theme: flow screen, 1280x800 ---
    if !small_only {
        sim.with_state(|s| {
            s.crow_mode = false;
            s.screen = m::Screen::PowerFlow;
            s.small_layout = false;
            s.light_theme = true;
        });
        let state = sim.snapshot();
        let path = out_dir.join("flow-1280x800-light.png");
        render(&ui, &window, &state, 1280, 800, path.to_str().unwrap());
    }

    // --- interaction shots ---
    // Menu open over the flow screen.
    sim.with_state(|s| {
        s.crow_mode = false;
        s.screen = m::Screen::PowerFlow;
        s.small_layout = false;
        s.light_theme = false;
    });
    sim.set_menu_open(true);
    {
        let state = sim.snapshot();
        ui.global::<Model>().set_menu_open(true);
        let path = out_dir.join("flow-menu-open-1280x800.png");
        render(&ui, &window, &state, 1280, 800, path.to_str().unwrap());
    }
    sim.set_menu_open(false);
    ui.global::<Model>().set_menu_open(false);

    // Settings with DHCP off and the keypad mid-edit (typed 192.168.1.6).
    sim.with_state(|s| {
        s.crow_mode = false;
        s.screen = m::Screen::Settings;
        s.small_layout = false;
        s.light_theme = false;
        s.net.dhcp = false;
        s.net_edit = [
            "192.168.1.6".to_string(),
            "255.255.255.0".to_string(),
            "192.168.1.1".to_string(),
            "192.168.1.1".to_string(),
        ];
        s.keypad_field = 0;
    });
    {
        let state = sim.snapshot();
        let path = out_dir.join("settings-dhcp-off-1280x800.png");
        render(&ui, &window, &state, 1280, 800, path.to_str().unwrap());
    }

    // Generator screen: exercise the slider callbacks end to end.
    sim.with_state(|s| {
        s.crow_mode = false;
        s.screen = m::Screen::Generator;
        s.small_layout = false;
        s.light_theme = false;
    });
    ui.global::<Model>().invoke_set_start_soc(20);
    ui.global::<Model>().invoke_set_stop_soc(95);
    ui.global::<Model>().invoke_set_min_run(4);
    ui.global::<Model>().invoke_gen_start();
    {
        let state = sim.snapshot();
        assert_eq!(state.gen.start_soc, 20, "start slider callback");
        assert_eq!(state.gen.stop_soc, 95, "stop slider callback");
        assert_eq!(state.gen.min_run_h, 4, "min-run slider callback");
        assert!(state.gen_locked, "generator stays locked");
        let path = out_dir.join("generator-sliders-1280x800.png");
        render(&ui, &window, &state, 1280, 800, path.to_str().unwrap());
    }

    // Stale-data shot: no poll ever arrived — every live reading renders
    // "—" and the STALE DATA badge shows (PLAN.md §4).
    sim.with_state(|s| {
        s.crow_mode = false;
        s.screen = m::Screen::PowerFlow;
        s.small_layout = false;
        s.light_theme = false;
        s.demo_mode = false;
        s.now_ms = 10_000;
        s.inverter_ts_ms = None;
        s.packs_ts_ms = None;
    });
    {
        let state = sim.snapshot();
        assert!(state.any_stale(), "stale shot must actually be stale");
        let path = out_dir.join("flow-stale-1280x800.png");
        render(&ui, &window, &state, 1280, 800, path.to_str().unwrap());
    }

    // --- clean-room UI: every Crow screen, 1280x800 light (the default)
    // --- plus dark and e-ink, and the small layout at 640x480. ---
    let crow_screens: [(m::CrowScreen, &str); 5] = [
        (m::CrowScreen::Flow, "crow-flow"),
        (m::CrowScreen::Charging, "crow-charging"),
        (m::CrowScreen::Battery, "crow-battery"),
        (m::CrowScreen::History, "crow-history"),
        (m::CrowScreen::Generator, "crow-generator"),
    ];
    // Light (default theme), 1280x800.
    for &(screen, name) in &crow_screens {
        sim.with_state(|s| {
            s.crow_mode = true;
            s.crow_screen = screen;
            s.crow_drawer_open = false;
            s.crow_battery_page = 0;
            s.small_layout = false;
            s.light_theme = true;
            s.eink_theme = false;
            s.demo_mode = true;
            s.now_ms = 10_000;
            s.mark_all_live();
        });
        let state = sim.snapshot();
        let path = out_dir.join(format!("{}-1280x800-light.png", name));
        render(&ui, &window, &state, 1280, 800, path.to_str().unwrap());
    }
    // Dark and E-ink, flow screen only, 1280x800.
    for (light, eink, theme) in [(false, false, "dark"), (false, true, "eink")] {
        sim.with_state(|s| {
            s.crow_mode = true;
            s.crow_screen = m::CrowScreen::Flow;
            s.crow_drawer_open = false;
            s.small_layout = false;
            s.light_theme = light;
            s.eink_theme = eink;
            s.demo_mode = true;
            s.now_ms = 10_000;
            s.mark_all_live();
        });
        let state = sim.snapshot();
        let path = out_dir.join(format!("crow-flow-1280x800-{}.png", theme));
        render(&ui, &window, &state, 1280, 800, path.to_str().unwrap());
    }
    // Small layout, every Crow screen, 640x480 light.
    for &(screen, name) in &crow_screens {
        sim.with_state(|s| {
            s.crow_mode = true;
            s.crow_screen = screen;
            s.crow_drawer_open = false;
            s.crow_battery_page = 0;
            s.small_layout = true;
            s.light_theme = true;
            s.eink_theme = false;
            s.demo_mode = true;
            s.now_ms = 10_000;
            s.mark_all_live();
        });
        let state = sim.snapshot();
        let path = out_dir.join(format!("{}-640x480-light.png", name));
        render(&ui, &window, &state, 640, 480, path.to_str().unwrap());
    }
    // Drawer open over the flow screen, 1280x800 light.
    sim.with_state(|s| {
        s.crow_mode = true;
        s.crow_screen = m::CrowScreen::Flow;
        s.crow_drawer_open = true;
        s.small_layout = false;
        s.light_theme = true;
        s.eink_theme = false;
        s.demo_mode = true;
        s.now_ms = 10_000;
        s.mark_all_live();
    });
    {
        let state = sim.snapshot();
        let path = out_dir.join("crow-drawer-open-1280x800.png");
        render(&ui, &window, &state, 1280, 800, path.to_str().unwrap());
    }
    // Drawer open, small layout 640x480 light (brand rows included).
    sim.with_state(|s| {
        s.small_layout = true;
    });
    {
        let state = sim.snapshot();
        let path = out_dir.join("crow-drawer-open-640x480.png");
        render(&ui, &window, &state, 640, 480, path.to_str().unwrap());
    }
    // Battery detail page 2 (packs 6-10), 1280x800 light.
    sim.with_state(|s| {
        s.crow_mode = true;
        s.crow_screen = m::CrowScreen::Battery;
        s.crow_drawer_open = false;
        s.crow_battery_page = 1;
        s.small_layout = false;
        s.light_theme = true;
        s.eink_theme = false;
        s.demo_mode = true;
        s.now_ms = 10_000;
        s.mark_all_live();
    });
    {
        let state = sim.snapshot();
        let path = out_dir.join("crow-battery-p2-1280x800.png");
        render(&ui, &window, &state, 1280, 800, path.to_str().unwrap());
    }

    // --- MQTT settings: list + edit at 1280x800, list + edit at the
    // --- 800x600 compact tier, list at 640x480 small. Sample values
    // --- come from sample_state (the approved preview).
    for (w, h, compact, small, editing, name) in [
        (
            1280usize,
            800usize,
            false,
            false,
            false,
            "mqtt-settings-1280x800.png",
        ),
        (
            1280,
            800,
            false,
            false,
            true,
            "mqtt-settings-edit-1280x800.png",
        ),
        (800, 600, true, false, false, "mqtt-settings-800x600.png"),
        (
            800,
            600,
            true,
            false,
            true,
            "mqtt-settings-edit-800x600.png",
        ),
        (640, 480, false, true, false, "mqtt-settings-640x480.png"),
    ] {
        sim.with_state(|s| {
            let sel = open_solar_esp32_common::selection::BrandSelection::from_keys(
                Some(&s.inverter_brand),
                Some(&s.battery_brand),
            );
            *s = open_solar_esp32_common::demo::sample_state_for(&sel);
            s.crow_mode = false;
            s.screen = m::Screen::Settings;
            s.settings_tab = 2;
            s.small_layout = small;
            s.compact_layout = compact;
            s.light_theme = false;
            if editing {
                s.mqtt.begin_edit(0);
            }
        });
        let state = sim.snapshot();
        render(
            &ui,
            &window,
            &state,
            w,
            h,
            out_dir.join(name).to_str().unwrap(),
        );
    }
    // --- OTA UPDATE settings: list + host editor at 1280x800, list at
    // --- the 800x600 compact tier and 640x480 small tier. Sample host
    // --- comes from sample_state.
    for (w, h, compact, small, editing, name) in [
        (
            1280usize,
            800usize,
            false,
            false,
            false,
            "update-settings-1280x800.png",
        ),
        (
            1280,
            800,
            false,
            false,
            true,
            "update-settings-edit-1280x800.png",
        ),
        (800, 600, true, false, false, "update-settings-800x600.png"),
        (640, 480, false, true, false, "update-settings-640x480.png"),
    ] {
        sim.with_state(|s| {
            let sel = open_solar_esp32_common::selection::BrandSelection::from_keys(
                Some(&s.inverter_brand),
                Some(&s.battery_brand),
            );
            *s = open_solar_esp32_common::demo::sample_state_for(&sel);
            s.crow_mode = false;
            s.screen = m::Screen::Settings;
            s.settings_tab = 3;
            s.small_layout = small;
            s.compact_layout = compact;
            s.light_theme = false;
            if editing {
                s.ota.begin_edit();
            }
        });
        let state = sim.snapshot();
        render(
            &ui,
            &window,
            &state,
            w,
            h,
            out_dir.join(name).to_str().unwrap(),
        );
    }
    // OTA host editor callback pass: clear, type a new host, commit;
    // CHECK in the simulator fails honestly (no daemon).
    sim.with_state(|s| {
        let sel = open_solar_esp32_common::selection::BrandSelection::from_keys(
            Some(&s.inverter_brand),
            Some(&s.battery_brand),
        );
        *s = open_solar_esp32_common::demo::sample_state_for(&sel);
        s.crow_mode = false;
        s.screen = m::Screen::Settings;
        s.settings_tab = 3;
        s.small_layout = false;
        s.compact_layout = false;
        s.light_theme = false;
    });
    ui.global::<Model>().invoke_ota_select_host();
    for _ in 0..12 {
        ui.global::<Model>().invoke_ota_key("\u{232b}".into());
    }
    for k in ["p", "i", ".", "l", "o", "c", "a", "l"] {
        ui.global::<Model>().invoke_ota_key(k.into());
    }
    ui.global::<Model>().invoke_ota_done();
    ui.global::<Model>().invoke_ota_check();
    {
        let state = sim.snapshot();
        assert_eq!(state.ota.host, "pi.local", "ota host edit commits");
        assert!(!state.ota.editing, "DONE leaves the editor");
        assert!(
            matches!(state.ota.status, m::ota::OtaState::Failed { .. }),
            "simulator CHECK is an honest failure, not a fake update"
        );
    }
    // MQTT editor callback pass: type a new host, walk fields, commit.
    sim.with_state(|s| {
        let sel = open_solar_esp32_common::selection::BrandSelection::from_keys(
            Some(&s.inverter_brand),
            Some(&s.battery_brand),
        );
        *s = open_solar_esp32_common::demo::sample_state_for(&sel);
        s.crow_mode = false;
        s.screen = m::Screen::Settings;
        s.settings_tab = 2;
        s.small_layout = false;
        s.compact_layout = false;
        s.light_theme = false;
    });
    ui.global::<Model>().invoke_mqtt_select_field(0);
    for k in ["\u{232b}"; 12] {
        ui.global::<Model>().invoke_mqtt_key(k.into());
    }
    for k in ["p", "i", ".", "l", "o", "c", "a", "l"] {
        ui.global::<Model>().invoke_mqtt_key(k.into());
    }
    ui.global::<Model>().invoke_mqtt_next_field(); // -> port
    ui.global::<Model>().invoke_mqtt_next_field(); // -> user
    ui.global::<Model>().invoke_mqtt_next_field(); // -> pass
    ui.global::<Model>().invoke_mqtt_toggle_symbols();
    ui.global::<Model>().invoke_mqtt_key("!".into());
    ui.global::<Model>().invoke_mqtt_done();
    {
        let state = sim.snapshot();
        assert_eq!(state.mqtt.host, "pi.local", "mqtt host edit commits");
        assert_eq!(state.mqtt.password, "panelpass!", "symbols layer types");
        assert!(!state.mqtt.editing, "DONE leaves the editor");
    }
    // Crow drawer MQTT entry lands on the classic MQTT tab.
    sim.with_state(|s| {
        s.crow_mode = true;
        s.crow_drawer_open = true;
    });
    ui.global::<Model>().invoke_crow_open_mqtt();
    {
        let state = sim.snapshot();
        assert!(
            !state.crow_mode && state.settings_tab == 2,
            "drawer opens MQTT tab"
        );
        assert_eq!(state.screen, m::Screen::Settings);
    }

    // --- demo inverter selection (Dec 13): SUNON 12 and RX-12K demo
    // days side by side — Flow, Inverter detail and the drawer brand
    // picker at 1280x800, Flow + detail at 640x480. Cycling the
    // picker in demo must re-shape strings/detail rows, not just the
    // title.
    for (key, want_strings) in [("deye", 2usize), ("ruixu", 4usize)] {
        sim.with_state(|s| {
            let sel = open_solar_esp32_common::selection::BrandSelection::from_keys(
                Some(key),
                Some("ruixu"),
            );
            *s = open_solar_esp32_common::demo::sample_state_for(&sel);
            open_solar_esp32_common::demo::tick_demo(s, 120.0);
            s.crow_mode = true;
            s.light_theme = true;
            s.eink_theme = false;
            s.small_layout = false;
        });
        {
            let state = sim.snapshot();
            assert!(state.demo_mode && state.gen_locked);
            assert_eq!(
                state.strings.iter().flatten().count(),
                want_strings,
                "{key}"
            );
            assert!(!state.detail_rows.is_empty(), "{key} demo detail rows");
        }
        for (screen, name, drawer) in [
            (m::CrowScreen::Flow, "flow", false),
            (m::CrowScreen::Inverter, "inverter-detail", false),
            (m::CrowScreen::Flow, "drawer", true),
        ] {
            sim.with_state(|s| {
                s.crow_screen = screen;
                s.crow_drawer_open = drawer;
                s.small_layout = false;
                s.now_ms = 10_000;
                s.mark_all_live();
            });
            let state = sim.snapshot();
            let path = out_dir.join(format!("demo-{key}-{name}-1280x800-light.png"));
            render(&ui, &window, &state, 1280, 800, path.to_str().unwrap());
        }
        for (screen, name) in [
            (m::CrowScreen::Flow, "flow"),
            (m::CrowScreen::Inverter, "inverter-detail"),
        ] {
            sim.with_state(|s| {
                s.crow_screen = screen;
                s.crow_drawer_open = false;
                s.small_layout = true;
                s.now_ms = 10_000;
                s.mark_all_live();
            });
            let state = sim.snapshot();
            let path = out_dir.join(format!("demo-{key}-{name}-640x480-light.png"));
            render(&ui, &window, &state, 640, 480, path.to_str().unwrap());
        }
    }

    println!("done — screenshots in {}", out_dir.display());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    /// Test double around [`Sim`] that probes whether the shared lock is
    /// free while a UI callback runs. The real `Sim::toggle_menu` takes
    /// the lock with a blocking `lock()`; this probe uses `try_lock`
    /// instead so that a regression (dispatching while holding the lock)
    /// makes the test FAIL instead of hanging the suite forever.
    struct ProbeActions {
        inner: Arc<Sim>,
        /// true when the last `toggle_menu` ran with the lock free.
        lock_free_during_callback: AtomicBool,
    }

    impl ProbeActions {
        /// The blocking variant, for the deadlock demonstration below:
        /// calls the real `Sim::toggle_menu`, which blocks on the lock.
        fn toggle_menu_blocking(&self) {
            self.inner.toggle_menu();
        }
    }

    impl UiActions for ProbeActions {
        fn navigate(&self, screen: i32) {
            self.inner.navigate(screen);
        }
        fn toggle_theme(&self) {
            self.inner.toggle_theme();
        }
        fn toggle_sound(&self) {
            self.inner.toggle_sound();
        }
        fn toggle_menu(&self) {
            match self.inner.panel.try_lock() {
                Ok(mut g) => {
                    g.flags.menu_open = !g.flags.menu_open;
                    self.lock_free_during_callback.store(true, Ordering::SeqCst);
                }
                Err(_) => {
                    // Lock held by the dispatch site: the real callback
                    // would block here forever. Record it, don't hang.
                    self.lock_free_during_callback
                        .store(false, Ordering::SeqCst);
                }
            }
        }
        fn toggle_dhcp(&self) {
            self.inner.toggle_dhcp();
        }
        fn cycle_inverter_brand(&self) {
            self.inner.cycle_inverter_brand();
        }
        fn cycle_battery_brand(&self) {
            self.inner.cycle_battery_brand();
        }
        fn keypad_press(&self, key: slint::SharedString) {
            self.inner.keypad_press(key);
        }
        fn next_field(&self) {
            self.inner.next_field();
        }
        fn select_field(&self, field: i32) {
            self.inner.select_field(field);
        }
        fn set_start_soc(&self, v: i32) {
            self.inner.set_start_soc(v);
        }
        fn set_stop_soc(&self, v: i32) {
            self.inner.set_stop_soc(v);
        }
        fn set_min_run(&self, v: i32) {
            self.inner.set_min_run(v);
        }
        fn gen_start(&self) {
            self.inner.gen_start();
        }
        fn gen_stop(&self) {
            self.inner.gen_stop();
        }
        fn crow_navigate(&self, screen: i32) {
            self.inner.crow_navigate(screen);
        }
        fn crow_toggle_drawer(&self) {
            match self.inner.panel.try_lock() {
                Ok(mut g) => {
                    g.state.crow_drawer_open = !g.state.crow_drawer_open;
                    self.lock_free_during_callback.store(true, Ordering::SeqCst);
                }
                Err(_) => {
                    // Lock held by the dispatch site: the real callback
                    // would block here forever. Record it, don't hang.
                    self.lock_free_during_callback
                        .store(false, Ordering::SeqCst);
                }
            }
        }
        fn crow_set_theme(&self, theme: i32) {
            self.inner.crow_set_theme(theme);
        }
        fn crow_battery_page(&self, page: i32) {
            self.inner.crow_battery_page(page);
        }
        fn crow_detail_page(&self, delta: i32) {
            self.inner.crow_detail_page(delta);
        }
        fn crow_set_mode(&self, crow: bool) {
            self.inner.crow_set_mode(crow);
        }
        fn settings_tab_select(&self, tab: i32) {
            self.inner.settings_tab_select(tab);
        }
        fn mqtt_toggle(&self) {
            self.inner.mqtt_toggle();
        }
        fn mqtt_select_field(&self, field: i32) {
            self.inner.mqtt_select_field(field);
        }
        fn mqtt_key(&self, key: slint::SharedString) {
            self.inner.mqtt_key(key);
        }
        fn mqtt_next_field(&self) {
            self.inner.mqtt_next_field();
        }
        fn mqtt_done(&self) {
            self.inner.mqtt_done();
        }
        fn mqtt_cancel(&self) {
            self.inner.mqtt_cancel();
        }
        fn mqtt_toggle_show_pass(&self) {
            self.inner.mqtt_toggle_show_pass();
        }
        fn mqtt_toggle_shift(&self) {
            self.inner.mqtt_toggle_shift();
        }
        fn mqtt_toggle_symbols(&self) {
            self.inner.mqtt_toggle_symbols();
        }
        fn crow_open_mqtt(&self) {
            self.inner.crow_open_mqtt();
        }
        fn ota_select_host(&self) {
            self.inner.ota_select_host();
        }
        fn ota_key(&self, key: slint::SharedString) {
            self.inner.ota_key(key);
        }
        fn ota_done(&self) {
            self.inner.ota_done();
        }
        fn ota_cancel(&self) {
            self.inner.ota_cancel();
        }
        fn ota_check(&self) {
            self.inner.ota_check();
        }
        fn ota_install(&self) {
            self.inner.ota_install();
        }
    }

    /// Regression test for the touch deadlock (Dec 8, 2026).
    ///
    /// The firmware main loop used to hold the shared `Mutex` guard
    /// across `window.dispatch_event_with_result(...)`. A tap's `clicked`
    /// callback locks the same mutex on the same thread, and `std::Mutex`
    /// is not re-entrant — so the tap deadlocked: I2C polling stopped,
    /// frames stopped, the task watchdog fired. The fix (firmware
    /// `src/main.rs`, same pattern as phase 1 below): snapshot the touch
    /// state, DROP the guard, dispatch, re-lock.
    ///
    /// Phase 1 dispatches a real tap on the hamburger through a real
    /// Slint window following the fixed pattern, and asserts the callback
    /// ran with the lock free and the tap took effect.
    ///
    /// Phase 2 pins the mechanism: a worker thread calling the real
    /// (blocking) callback while the main thread holds the lock does not
    /// complete within 2 s — that is the deadlock. It completes as soon
    /// as the lock is released, so the test cleans up after itself.
    #[test]
    fn tap_dispatch_does_not_deadlock() {
        let platform = SimPlatform::new();
        let window = platform.window.clone();
        slint::platform::set_platform(Box::new(platform)).unwrap();
        let ui = MainWindow::new().unwrap();
        let demo_sel = open_solar_esp32_common::selection::BrandSelection::from_keys(
            demo_inverter.as_deref(),
            demo_battery.as_deref(),
        );
        let mut demo_state = open_solar_esp32_common::demo::sample_state_for(&demo_sel);
        open_solar_esp32_common::demo::tick_demo(&mut demo_state, 120.0);
        let sim = Arc::new(Sim::new(demo_state));
        let probe = Arc::new(ProbeActions {
            inner: sim.clone(),
            lock_free_during_callback: AtomicBool::new(false),
        });
        wire_callbacks(&ui, probe.clone());
        // MainWindow only declares a preferred size now (800x600 tier);
        // give the test window the panel size before tapping.
        window.set_size(slint::PhysicalSize::new(1280, 800));
        push_state(&ui, &sim.snapshot());

        // --- phase 1: fixed pattern — snapshot, drop, dispatch, re-lock.
        // Crow hamburger: x 19..90, y 10..80 in the 1280x800 window (the
        // Crow UI is the default now, so the tap hits the Crow drawer,
        // not the classic menu).
        use slint::platform::{PointerEventButton, WindowEvent};
        let pos = slint::LogicalPosition::new(40.0, 34.0);
        {
            let g = sim.panel.lock().unwrap();
            assert!(!g.state.crow_drawer_open, "drawer starts closed");
        } // guard dropped before dispatch — this is the fix.
        let _ = window.dispatch_event_with_result(WindowEvent::PointerPressed {
            position: pos,
            button: PointerEventButton::Left,
        });
        let _ = window.dispatch_event_with_result(WindowEvent::PointerReleased {
            position: pos,
            button: PointerEventButton::Left,
        });
        assert!(
            probe.lock_free_during_callback.load(Ordering::SeqCst),
            "callback must run with the shared lock free (guard dropped before dispatch)"
        );
        assert!(
            sim.panel.lock().unwrap().state.crow_drawer_open,
            "tap must toggle the drawer"
        );

        // --- phase 2: the old pattern deadlocks (mechanism proof).
        let (tx, rx) = mpsc::channel();
        let probe2 = probe.clone();
        let guard = sim.panel.lock().unwrap(); // held across the call…
        let worker = std::thread::spawn(move || {
            probe2.toggle_menu_blocking(); // …blocks on the same lock…
            let _ = tx.send(());
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)),
            Err(mpsc::RecvTimeoutError::Timeout),
            "callback called while its lock is held must block (deadlock)"
        );
        drop(guard); // …and completes as soon as the lock is released.
        assert!(
            rx.recv_timeout(Duration::from_secs(2)).is_ok(),
            "callback must complete once the lock is released"
        );
        worker.join().unwrap();
    }
}
