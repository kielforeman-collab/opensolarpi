//! Split out of `main.rs` — moved verbatim.

use super::lcars_widgets::bar_label;
use super::lcars_widgets::lcars_button;
use super::lcars_widgets::lcars_text_edit;
use super::App;
use super::FetchKind;
use crate::api::GuiMode;
use egui::FontFamily;
use egui::FontId;
use egui::RichText;
use std::time::Duration;
use std::time::Instant;

impl App {
    pub(crate) fn settings_view(&mut self, ui: &mut egui::Ui) {
        bar_label(ui, "SETTINGS", crate::lcars::bright_blue(), self.scale);
        // Reload + sign-in note share one row so the toggles below get
        // the vertical room.
        ui.horizontal(|ui| {
            if lcars_button(
                ui,
                "Reload from daemon",
                crate::lcars::bright_blue(),
                170.0 * self.scale,
                20.0 * self.scale,
            ) {
                self.refresh_settings();
            }
            self.need_auth_note(ui);
        });
        if !self.settings_msg.is_empty() {
            ui.label(RichText::new(&self.settings_msg).color(crate::lcars::text()));
        }
        ui.horizontal(|ui| {
            // Section list, two columns of seven: 20 px buttons fit
            // the content area (~254 px at s=1) with no scrolling.
            ui.horizontal(|ui| {
                for col in 0..2 {
                    ui.vertical(|ui| {
                        for (i, title) in crate::settings::SECTION_TITLES
                            .iter()
                            .enumerate()
                            .skip(col * 7)
                            .take(7)
                        {
                            let active = self.settings_section == i;
                            let color = if active {
                                crate::lcars::accent()
                            } else {
                                crate::lcars::desaturate(crate::lcars::bright_blue(), 0.7)
                            };
                            if lcars_button(ui, title, color, 170.0 * self.scale, 20.0 * self.scale)
                            {
                                self.settings_section = i;
                                self.show_all_fields = false;
                            }
                            ui.add_space(2.0 * self.scale);
                        }
                    });
                    if col == 0 {
                        ui.add_space(8.0 * self.scale);
                    }
                }
            });
            ui.separator();
            ui.vertical(|ui| {
                let section = self.settings_section;
                bar_label(
                    ui,
                    crate::settings::SECTION_TITLES[section]
                        .to_uppercase()
                        .as_str(),
                    crate::lcars::accent(),
                    self.scale,
                );
                match section {
                    1 => self.settings_devices(ui),
                    11 => self.settings_profiles(ui),
                    12 => self.settings_appearance(ui),
                    13 => self.settings_security(ui),
                    _ => self.settings_generic(ui, section),
                }
            });
        });
    }

    pub(crate) fn settings_generic(&mut self, ui: &mut egui::Ui, section: usize) {
        let fields = crate::settings::section_fields(section);
        // Basic fields only by default (first three); the rest sit
        // behind a toggle so the section fits 1024x600 with no
        // scrolling — section 0 has 15 fields.
        let total = fields.len();
        let shown = if total <= 3 || self.show_all_fields {
            total
        } else {
            3
        };
        for def in fields.iter().take(shown) {
            let key = format!("{section}:{}", def.path);
            let mut text = self.field_value(section, def.path, def.kind);
            ui.horizontal(|ui| {
                ui.label(def.label);
                match def.kind {
                    "bool" => {
                        let mut on = text == "true";
                        if ui.checkbox(&mut on, "").changed() {
                            self.drafts.insert(key.clone(), on.to_string());
                        }
                    }
                    _ => {
                        let resp = lcars_text_edit(ui, &mut text, 280.0 * self.scale, self.scale);
                        if resp.changed() {
                            self.drafts.insert(key.clone(), text);
                        }
                        if !def.hint.is_empty() {
                            ui.label(RichText::new(def.hint).small().color(crate::lcars::text()));
                        }
                    }
                }
            });
        }
        if total > 3 {
            ui.add_space(6.0 * self.scale);
            let label = if self.show_all_fields {
                "Show fewer fields ▴".to_string()
            } else {
                format!("Show all {} fields ▾", total)
            };
            if lcars_button(
                ui,
                &label,
                crate::lcars::bright_blue(),
                220.0 * self.scale,
                20.0 * self.scale,
            ) {
                self.show_all_fields = !self.show_all_fields;
            }
        }
        ui.add_space(6.0 * self.scale);
        if lcars_button(
            ui,
            &format!("Save {}", crate::settings::SECTION_TITLES[section]),
            crate::lcars::accent(),
            220.0 * self.scale,
            22.0 * self.scale,
        ) {
            self.save_settings_section(section);
        }
    }

    pub(crate) fn settings_devices(&mut self, ui: &mut egui::Ui) {
        ui.label("Devices from the daemon config. Add or edit a device, then press Save Devices.");
        if let Some(cfg) = &self.config {
            if let Some(devs) = cfg.get("devices").and_then(|d| d.as_array()) {
                for d in devs {
                    ui.label(format!(
                        "{} — {} · {} · {}",
                        d.get("id").and_then(|v| v.as_str()).unwrap_or("?"),
                        d.get("name").and_then(|v| v.as_str()).unwrap_or("?"),
                        d.get("transport_type")
                            .and_then(|v| v.as_str())
                            .unwrap_or("?"),
                        d.get("host").and_then(|v| v.as_str()).unwrap_or("")
                    ));
                }
            }
        }
        ui.add_space(8.0 * self.scale);
        bar_label(ui, "ADD DEVICE", crate::lcars::bright_blue(), self.scale);
        ui.horizontal(|ui| {
            ui.label("ID:");
            lcars_text_edit(ui, &mut self.dev_name, 110.0 * self.scale, self.scale);
            ui.label("Transport:");
            egui::ComboBox::from_id_salt("dev_transport")
                .selected_text(&self.dev_transport)
                .show_ui(ui, |ui| {
                    for t in ["modbus_tcp", "modbus_rtu"] {
                        ui.selectable_value(&mut self.dev_transport, t.to_string(), t);
                    }
                });
            ui.label("Host:");
            lcars_text_edit(ui, &mut self.dev_host, 120.0 * self.scale, self.scale);
            ui.label("Port:");
            lcars_text_edit(ui, &mut self.dev_port, 50.0 * self.scale, self.scale);
            ui.label("Unit:");
            lcars_text_edit(ui, &mut self.dev_unit, 40.0 * self.scale, self.scale);
        });
        if lcars_button(
            ui,
            "Add device",
            crate::lcars::accent(),
            120.0 * self.scale,
            30.0 * self.scale,
        ) {
            let mut dev = serde_json::json!({
                "id": self.dev_name.trim(),
                "name": self.dev_name.trim(),
                "transport_type": self.dev_transport,
                "host": self.dev_host.trim(),
                "port": self.dev_port.trim().parse::<u16>().unwrap_or(502),
                "unit_id": self.dev_unit.trim().parse::<u8>().unwrap_or(1),
            });
            if self.dev_transport == "modbus_rtu" {
                dev["transport_type"] = serde_json::json!("modbus_rtu");
            }
            match crate::settings::validate_device(&dev, true, &[]) {
                Ok(()) => {
                    if let Some(mut cfg) = self.config.clone() {
                        let arr = cfg.get_mut("devices").and_then(|d| d.as_array_mut());
                        if let Some(arr) = arr {
                            arr.push(dev);
                            match self.api.save_config(&cfg) {
                                Ok(_) => {
                                    self.dev_msg = "Device added.".to_string();
                                    self.refresh_settings();
                                }
                                Err(e) => self.dev_msg = format!("Save failed: {e}"),
                            }
                        } else {
                            self.dev_msg = "Config has no devices array.".to_string();
                        }
                    } else {
                        self.dev_msg = "Load the config first (Reload).".to_string();
                    }
                }
                Err(e) => self.dev_msg = format!("Invalid device: {e}"),
            }
        }
        if !self.dev_msg.is_empty() {
            ui.label(&self.dev_msg);
        }
    }

    pub(crate) fn settings_profiles(&mut self, ui: &mut egui::Ui) {
        ui.label("Shipped hardware profiles are read-only. Custom profiles can be added (YAML) or deleted.");
        if self.profiles.is_none()
            && self
                .profiles_fetch_at
                .map(|t| t.elapsed() > Duration::from_secs(10))
                .unwrap_or(true)
        {
            self.profiles_fetch_at = Some(Instant::now());
            self.spawn_fetch(FetchKind::ProfilesBundle);
        }
        if let Some(p) = &self.profiles {
            if let Some(arr) = p.as_array() {
                ui.label(format!(
                    "{} shipped profiles (all register_map_verified: false until a live scan).",
                    arr.len()
                ));
            }
        }
        // Collect ids instead of deep-cloning the Value per frame.
        let custom_ids: Vec<String> = self
            .custom_profiles
            .as_ref()
            .and_then(|cp| cp.get("profiles"))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|pr| {
                        pr.get("id")
                            .and_then(|v| v.as_str())
                            .unwrap_or("?")
                            .to_string()
                    })
                    .collect()
            })
            .unwrap_or_default();
        {
            for id in &custom_ids {
                let id = id.as_str();
                {
                    ui.horizontal(|ui| {
                        ui.label(format!("Custom: {id}"));
                        if lcars_button(
                            ui,
                            "Delete",
                            crate::lcars::orange_red(),
                            70.0 * self.scale,
                            24.0 * self.scale,
                        ) {
                            match self.api.delete_custom_profile(id) {
                                Ok(_) => {
                                    self.profile_msg = format!("Deleted {id}.");
                                    self.spawn_fetch(FetchKind::ProfilesBundle);
                                }
                                Err(e) => self.profile_msg = format!("Delete failed: {e}"),
                            }
                        }
                    });
                }
            }
        }
        ui.add_space(6.0 * self.scale);
        ui.label("New custom profile (YAML):");
        ui.add(
            egui::TextEdit::multiline(&mut self.profile_yaml)
                .desired_width(560.0 * self.scale)
                .desired_rows(8)
                .font(FontId::new(
                    (13.0 * self.scale).max(9.0),
                    FontFamily::Name(crate::lcars::FONT_ANTONIO.into()),
                ))
                .text_color(crate::lcars::text()),
        );
        ui.horizontal(|ui| {
            if lcars_button(
                ui,
                "Validate YAML",
                crate::lcars::bright_blue(),
                120.0 * self.scale,
                26.0 * self.scale,
            ) {
                match self.api.validate_profile_yaml(&self.profile_yaml.clone()) {
                    Ok(v) => {
                        self.profile_msg = format!(
                            "Validate: {}",
                            v.get("message").and_then(|m| m.as_str()).unwrap_or("ok")
                        )
                    }
                    Err(e) => self.profile_msg = format!("Validate failed: {e}"),
                }
            }
            if lcars_button(
                ui,
                "Save custom profile",
                crate::lcars::accent(),
                160.0 * self.scale,
                26.0 * self.scale,
            ) {
                match self
                    .api
                    .save_custom_profile_yaml(&self.profile_yaml.clone())
                {
                    Ok(v) => {
                        self.profile_msg = format!(
                            "Saved: {}",
                            v.get("message").and_then(|m| m.as_str()).unwrap_or("ok")
                        );
                        self.spawn_fetch(FetchKind::ProfilesBundle);
                    }
                    Err(e) => self.profile_msg = format!("Save failed: {e}"),
                }
            }
            if !self.profile_msg.is_empty() {
                ui.label(&self.profile_msg);
            }
        });
    }

    pub(crate) fn settings_appearance(&mut self, ui: &mut egui::Ui) {
        ui.label("LCARS theme for this device (saved on this device only). Shapes and elbows stay the same in every theme — only the palette changes.");
        // Two rows of three: six 180 px buttons do not fit one row of
        // the ~600 px settings column.
        for row in crate::lcars::Theme::all().chunks(3) {
            ui.horizontal(|ui| {
                for t in row.iter().copied() {
                    let active = self.theme == t;
                    let color = if active {
                        crate::lcars::accent()
                    } else {
                        crate::lcars::desaturate(crate::lcars::bright_blue(), 0.7)
                    };
                    if lcars_button(ui, t.label(), color, 180.0 * self.scale, 28.0 * self.scale) {
                        self.theme = t;
                        crate::lcars::set_theme(t);
                        crate::api::save_theme(t.id());
                        self.apply_theme(ui.ctx());
                    }
                }
            });
            ui.add_space(6.0 * self.scale);
        }
        ui.add_space(10.0 * self.scale);
        bar_label(
            ui,
            "HOME SCREEN (GUI MODE)",
            crate::lcars::bright_blue(),
            self.scale,
        );
        ui.label("LCARS is the default on first boot. The mockup is the reworked light power-flow schematic — five nodes, SoC the biggest number, generator Start/Stop on the home screen — desktop 1024x600 only. Saved on this device only.");
        ui.horizontal(|ui| {
            for (mode, label) in [
                (GuiMode::Lcars, "LCARS (default)"),
                (GuiMode::Mockup, "Mockup"),
            ] {
                let active = self.gui_mode == mode;
                let color = if active {
                    crate::lcars::accent()
                } else {
                    crate::lcars::desaturate(crate::lcars::bright_blue(), 0.7)
                };
                if lcars_button(ui, label, color, 180.0 * self.scale, 28.0 * self.scale) {
                    self.gui_mode = mode;
                    crate::api::save_gui_mode(mode);
                }
            }
        });
        ui.add_space(10.0 * self.scale);
        bar_label(
            ui,
            "INTERFACE SOUNDS",
            crate::lcars::bright_blue(),
            self.scale,
        );
        ui.horizontal(|ui| {
            ui.label(if self.sounds_enabled {
                "Sounds: on"
            } else {
                "Sounds: off (default)"
            });
            let label = if self.sounds_enabled {
                "Turn sounds off"
            } else {
                "Turn sounds on"
            };
            if lcars_button(
                ui,
                label,
                crate::lcars::accent(),
                150.0 * self.scale,
                28.0 * self.scale,
            ) {
                self.sounds_enabled = !self.sounds_enabled;
                crate::sound::set_enabled(self.sounds_enabled);
                crate::api::save_sounds_enabled(self.sounds_enabled);
                if self.sounds_enabled {
                    crate::sound::play(crate::lcars::SoundEvent::ViewSwitch);
                }
            }
        });
        ui.label("Synthesised Star Trek-style chirps for taps, view switches and alerts. Off by default.");
    }

    pub(crate) fn settings_security(&mut self, ui: &mut egui::Ui) {
        ui.label("Edge admin sign-in and two-factor sign-in. Read-only data stays public — only writes and settings need a sign-in.");
        ui.horizontal(|ui| {
            ui.label(if self.authed {
                "Signed in as Edge Admin."
            } else {
                "Not signed in."
            });
            if self.authed
                && lcars_button(
                    ui,
                    "Sign out",
                    crate::lcars::bright_blue(),
                    90.0 * self.scale,
                    26.0 * self.scale,
                )
            {
                let _ = self.api.logout();
                crate::api::clear_token();
                self.api.token = None;
                self.authed = false;
            }
        });
        ui.add_space(8.0 * self.scale);
        bar_label(
            ui,
            "TWO-FACTOR (TOTP)",
            crate::lcars::bright_blue(),
            self.scale,
        );
        if !self.authed {
            ui.label("Sign in first (top bar).");
            return;
        }
        if self.totp_uri.is_none() {
            if lcars_button(
                ui,
                "Set up TOTP (get secret + QR)",
                crate::lcars::accent(),
                230.0 * self.scale,
                28.0 * self.scale,
            ) {
                match self.api.setup_totp() {
                    Ok(v) => {
                        self.totp_secret = v
                            .get("secret")
                            .and_then(|s| s.as_str())
                            .map(|s| s.to_string());
                        self.totp_uri = v
                            .get("otpauth_uri")
                            .and_then(|s| s.as_str())
                            .map(|s| s.to_string());
                        self.totp_msg =
                            "Scan the QR with your authenticator app, then enter a code to enable."
                                .to_string();
                    }
                    Err(e) => self.totp_msg = format!("TOTP setup failed: {e}"),
                }
            }
        }
        if let Some(uri) = self.totp_uri.clone() {
            if self.totp_tex.is_none() || self.totp_tex_uri != uri {
                if let Some(img) = crate::auth::qr_image(&uri, 0) {
                    self.totp_tex = Some(ui.ctx().load_texture(
                        "totp-qr",
                        img,
                        egui::TextureOptions::NEAREST,
                    ));
                    self.totp_tex_uri = uri.clone();
                }
            }
            if let Some(tex) = &self.totp_tex {
                ui.image((
                    tex.id(),
                    egui::Vec2::new(180.0 * self.scale, 180.0 * self.scale),
                ));
            }
            if let Some(secret) = &self.totp_secret {
                ui.label(format!("Secret (type it in if you cannot scan): {secret}"));
            }
            ui.horizontal(|ui| {
                ui.label("Code:");
                lcars_text_edit(ui, &mut self.totp_code, 100.0 * self.scale, self.scale);
                if lcars_button(
                    ui,
                    "Enable TOTP",
                    crate::lcars::accent(),
                    120.0 * self.scale,
                    28.0 * self.scale,
                ) {
                    match self.api.enable_totp(&self.totp_code.clone()) {
                        Ok(_) => {
                            self.totp_msg = "TOTP enabled.".to_string();
                            self.totp_secret = None;
                            self.totp_uri = None;
                            self.totp_tex = None;
                        }
                        Err(e) => self.totp_msg = format!("Enable failed: {e}"),
                    }
                    self.totp_code.clear();
                }
            });
        }
        ui.horizontal(|ui| {
            if lcars_button(ui, "Disable TOTP (needs password)", crate::lcars::orange_red(), 230.0 * self.scale, 28.0 * self.scale) {
                // Password is entered in the login box; reuse it if present.
                let pw = self.login_password.clone();
                if pw.is_empty() {
                    self.totp_msg = "Enter your admin password in the top-bar sign-in box first, then press Disable.".to_string();
                } else {
                    match self.api.disable_totp(&pw) {
                        Ok(_) => self.totp_msg = "TOTP disabled.".to_string(),
                        Err(e) => self.totp_msg = format!("Disable failed: {e}"),
                    }
                }
            }
            if !self.totp_msg.is_empty() {
                ui.label(&self.totp_msg);
            }
        });
        ui.label("Note: there are no recovery codes yet — keep the authenticator secret safe.");
    }
}
