//! Split from `views.rs` (Phase 2.2) — moved verbatim.

#[allow(unused_imports)]
use super::*;
#[allow(unused_imports)]
use crate::lcars_widgets::bar_label;
use crate::lcars_widgets::lcars_button;
use crate::lcars_widgets::lcars_button_enabled;
use crate::lcars_widgets::lcars_text_edit;
use crate::lcars_widgets::readings_row;
use crate::App;
use crate::FetchKind;
use egui::FontFamily;
use egui::FontId;
use egui::RichText;
use std::time::Duration;
use std::time::Instant;

impl App {
    pub(crate) fn controls_view(&mut self, ui: &mut egui::Ui) {
        bar_label(ui, "CONTROLS", crate::lcars::accent(), self.scale);
        let ro = self.read_only.unwrap_or(true);
        if ro {
            ui.label(
                RichText::new("Read-only mode is ON — writes are blocked by the daemon. Turn it off in Settings → Write Safety (admin).")
                    .color(crate::lcars::orange_red()),
            );
        }
        self.need_auth_note(ui);
        if lcars_button(
            ui,
            "Reload control state",
            crate::lcars::bright_blue(),
            170.0 * self.scale,
            26.0 * self.scale,
        ) {
            self.load_control_state();
        }
        if !self.ctl_msg.is_empty() {
            ui.label(RichText::new(&self.ctl_msg).color(crate::lcars::text()));
        }
        let enabled = self.authed && !ro;
        ui.add_space(8.0 * self.scale);
        bar_label(
            ui,
            "GENERATOR (AGS)",
            crate::lcars::orange_red(),
            self.scale,
        );
        ui.horizontal(|ui| {
            for cmd in ["start", "stop", "exercise", "auto"] {
                let armed = self.ags_armed.as_deref() == Some(cmd);
                let label = if armed { format!("Confirm {cmd}?") } else { cmd.to_string() };
                if lcars_button_enabled(ui, &label, crate::lcars::accent(), 110.0 * self.scale, 30.0 * self.scale, enabled) {
                    if armed {
                        let fuel = self.ags_fuel.trim().parse::<f64>().ok();
                        match self.api.ags_command(cmd, fuel) {
                            Ok(v) => self.ctl_msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("OK").to_string(),
                            Err(e) => self.ctl_msg = format!("AGS {cmd} failed: {e}"),
                        }
                        self.ags_armed = None;
                    } else {
                        self.ags_armed = Some(cmd.to_string());
                        self.ctl_msg = format!("{cmd} is armed — press again to confirm. Generator commands always ask twice.");
                    }
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label("Fuel added (units):");
            lcars_text_edit(ui, &mut self.ags_fuel, 60.0 * self.scale, self.scale);
            if lcars_button_enabled(
                ui,
                "Log fuel",
                crate::lcars::accent(),
                90.0 * self.scale,
                26.0 * self.scale,
                enabled,
            ) {
                let fuel = self.ags_fuel.trim().parse::<f64>().ok();
                match self.api.ags_command("log_fuel", fuel) {
                    Ok(v) => {
                        self.ctl_msg = v
                            .get("message")
                            .and_then(|m| m.as_str())
                            .unwrap_or("OK")
                            .to_string()
                    }
                    Err(e) => self.ctl_msg = format!("Log fuel failed: {e}"),
                }
            }
        });
        ui.add_space(8.0 * self.scale);
        bar_label(ui, "LOAD SHEDDING", crate::lcars::bright_blue(), self.scale);
        // Collect the few display strings instead of deep-cloning
        // the whole offgrid-status Value tree every frame.
        let load_rows: Vec<(&'static str, String, String, String)> = self
            .offgrid_status
            .as_ref()
            .map(|st| {
                let mut rows = Vec::new();
                for kind in ["shed", "dump"] {
                    if let Some(arr) = st
                        .get("loads")
                        .and_then(|l| l.get(kind))
                        .and_then(|v| v.as_array())
                    {
                        for l in arr {
                            let id = l.get("id").and_then(|v| v.as_str()).unwrap_or("?");
                            rows.push((
                                kind,
                                id.to_string(),
                                l.get("name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or(id)
                                    .to_string(),
                                l.get("state")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("?")
                                    .to_string(),
                            ));
                        }
                    }
                }
                rows
            })
            .unwrap_or_default();
        {
            for (kind, id, name, state) in &load_rows {
                {
                    {
                        let id = id.as_str();
                        let name = name.as_str();
                        let state = state.as_str();
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{name} ({kind}): {state}"))
                                    .font(FontId::new(
                                        (12.0 * self.scale).max(9.0),
                                        FontFamily::Name(crate::lcars::FONT_ANTONIO.into()),
                                    ))
                                    .color(crate::lcars::text()),
                            );
                            for mode in ["auto", "shed", "restore", "force_on", "force_off"] {
                                if lcars_button_enabled(
                                    ui,
                                    mode,
                                    crate::lcars::bright_blue(),
                                    80.0 * self.scale,
                                    26.0 * self.scale,
                                    enabled,
                                ) {
                                    match self.api.load_override(*kind, id, mode) {
                                        Ok(v) => {
                                            self.ctl_msg = v
                                                .get("message")
                                                .and_then(|m| m.as_str())
                                                .unwrap_or("OK")
                                                .to_string()
                                        }
                                        Err(e) => {
                                            self.ctl_msg = format!("Load override failed: {e}")
                                        }
                                    }
                                    self.load_control_state();
                                }
                            }
                        });
                    }
                }
            }
        }
        ui.add_space(8.0 * self.scale);
        bar_label(ui, "EV CHARGER", crate::lcars::bright_blue(), self.scale);
        if self
            .ev_fetch_at
            .map(|t| t.elapsed() > Duration::from_secs(15))
            .unwrap_or(true)
        {
            self.ev_fetch_at = Some(Instant::now());
            self.spawn_fetch(FetchKind::EvStatus);
        }
        if let Some(ev) = &self.ev_status {
            readings_row(
                ui,
                "MODE",
                &format!(
                    "{} · {} A",
                    ev.get("mode").and_then(|v| v.as_str()).unwrap_or("?"),
                    ev.get("amps").and_then(|v| v.as_f64()).unwrap_or(0.0)
                ),
                self.scale,
            );
        }
        ui.horizontal(|ui| {
            ui.label("Amps:");
            lcars_text_edit(ui, &mut self.ev_amps, 50.0 * self.scale, self.scale);
            for mode in ["auto_solar", "charge", "pause"] {
                if lcars_button_enabled(
                    ui,
                    mode,
                    crate::lcars::bright_blue(),
                    90.0 * self.scale,
                    26.0 * self.scale,
                    enabled,
                ) {
                    let amps = self.ev_amps.trim().parse::<f64>().ok();
                    match self.api.ev_control(mode, amps) {
                        Ok(v) => {
                            self.ctl_msg = v
                                .get("message")
                                .and_then(|m| m.as_str())
                                .unwrap_or("OK")
                                .to_string()
                        }
                        Err(e) => self.ctl_msg = format!("EV control failed: {e}"),
                    }
                }
            }
        });
        ui.add_space(8.0 * self.scale);
        bar_label(
            ui,
            "WRITE A DEVICE SETTING",
            crate::lcars::bright_blue(),
            self.scale,
        );
        ui.label("Writes are capped by the daemon (daily cap, cooldown) and audited. Dry-run first is recommended.");
        ui.horizontal(|ui| {
            ui.label("Device:");
            lcars_text_edit(ui, &mut self.ws_device, 120.0 * self.scale, self.scale);
            ui.label("Key:");
            lcars_text_edit(ui, &mut self.ws_key, 140.0 * self.scale, self.scale);
            ui.label("Value:");
            lcars_text_edit(ui, &mut self.ws_value, 80.0 * self.scale, self.scale);
            ui.checkbox(&mut self.ws_dry_run, "Dry run");
            if lcars_button_enabled(
                ui,
                "Write",
                crate::lcars::accent(),
                80.0 * self.scale,
                26.0 * self.scale,
                enabled,
            ) {
                if let Ok(v) = self.ws_value.trim().parse::<f64>() {
                    match self.api.write_setting(
                        &self.ws_device.clone(),
                        &self.ws_key.clone(),
                        v,
                        self.ws_dry_run,
                    ) {
                        Ok(r) => {
                            self.ctl_msg = format!(
                                "Write result: {}",
                                r.get("status").and_then(|s| s.as_str()).unwrap_or("?")
                            )
                        }
                        Err(e) => self.ctl_msg = format!("Write failed: {e}"),
                    }
                } else {
                    self.ctl_msg = "Value must be a number.".to_string();
                }
            }
        });
    }
}
