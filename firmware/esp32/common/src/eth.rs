//! Ethernet for the P4 panels (wired only — Kiel: "I like hardwired
//! only"; the P4 has no Wi-Fi radio, so slint/agc are Ethernet-only
//! and the S3 CrowPanel is the Wi-Fi variant — see `wifi`).
//!
//! P4 internal EMAC + RMII PHY over `esp_idf_svc::eth`. DHCP by default;
//! static IP/mask/gateway/DNS from NVS when DHCP is off. Link status and
//! the current IP feed the Settings screen. Shared by both P4
//! variants; compiled only on `riscv32` (the S3 has no EMAC).
//!
//! **RMII pins and PHY model are UNVERIFIED (PLAN.md Q1).** The pin
//! numbers and `LAN87XX` below are placeholders: the EMAC signals are
//! routable on the P4, so any GPIO works in principle, but the board wires
//! specific ones. Until they are set from the board schematic, `bring_up`
//! fails (or the link never comes up) and the UI shows
//! "Ethernet · Disconnected" — a safe failure, not a crash.
//! The 50 MHz RMII reference clock is taken as an *input* from the PHY
//! (the usual LAN8720 wiring); if the board instead expects the P4 to
//! generate it, switch to `RmiiClockConfig::Output`.

use embedded_svc::ipv4::{ClientConfiguration, ClientSettings, Configuration as IpConfiguration};
use esp_idf_svc::eth::{
    EspEth, EthConfiguration, EthDriver, RmiiClockConfig, RmiiEth, RmiiEthChipset,
};
use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::gpio::{AnyIOPin, AnyInputPin};
use esp_idf_svc::hal::mac::MAC;
use esp_idf_svc::ipv4::{Mask, Subnet};
use esp_idf_svc::netif::{EspNetif, NetifConfiguration};
use esp_idf_svc::sys::EspError;
use std::net::Ipv4Addr;

use open_solar_esp32_model::NetworkSettings;

/// RMII data pins — UNVERIFIED placeholders (PLAN.md Q1).
pub const RMII_RDX0: i32 = 44;
pub const RMII_RDX1: i32 = 43;
pub const RMII_CRS_DV: i32 = 42;
pub const RMII_MDC: i32 = 41;
pub const RMII_TXD1: i32 = 40;
pub const RMII_TX_EN: i32 = 39;
pub const RMII_TXD0: i32 = 38;
pub const RMII_MDIO: i32 = 37;
/// 50 MHz RMII reference clock input (from the PHY).
pub const RMII_REF_CLK: i32 = 36;
/// PHY reset GPIO. None = the board holds reset itself (or ties it high).
pub const RMII_PHY_RST: Option<i32> = None;
/// PHY model — UNVERIFIED. LAN8720 is the most common PHY on these boards.
pub const PHY_CHIPSET: RmiiEthChipset = RmiiEthChipset::LAN87XX;

pub struct EthNetwork<'d> {
    eth: EspEth<'d, RmiiEth>,
}

impl<'d> EthNetwork<'d> {
    pub fn bring_up(
        mac: MAC<'d>,
        sysloop: EspSystemEventLoop,
        net: &NetworkSettings,
    ) -> Result<Self, EspError> {
        let eth_config = EthConfiguration::default();
        let driver = EthDriver::new_rmii(
            mac,
            unsafe { AnyIOPin::steal(RMII_RDX0 as u8) },
            unsafe { AnyIOPin::steal(RMII_RDX1 as u8) },
            unsafe { AnyIOPin::steal(RMII_CRS_DV as u8) },
            unsafe { AnyIOPin::steal(RMII_MDC as u8) },
            unsafe { AnyIOPin::steal(RMII_TXD1 as u8) },
            unsafe { AnyIOPin::steal(RMII_TX_EN as u8) },
            unsafe { AnyIOPin::steal(RMII_TXD0 as u8) },
            unsafe { AnyIOPin::steal(RMII_MDIO as u8) },
            RmiiClockConfig::Input(unsafe { AnyInputPin::steal(RMII_REF_CLK as u8) }),
            RMII_PHY_RST.map(|n| unsafe { AnyIOPin::steal(n as u8) }),
            PHY_CHIPSET,
            None, // PHY address: auto-detect
            &eth_config,
            sysloop,
        )?;

        let eth = if net.dhcp {
            EspEth::wrap(driver)?
        } else {
            let mut conf = NetifConfiguration::eth_default_client();
            conf.ip_configuration = Some(IpConfiguration::Client(ClientConfiguration::Fixed(
                ClientSettings {
                    ip: Ipv4Addr::from(net.ip),
                    subnet: Subnet {
                        gateway: Ipv4Addr::from(net.gateway),
                        mask: Mask(mask_to_prefix(net.mask)),
                    },
                    dns: Some(Ipv4Addr::from(net.dns)),
                    secondary_dns: None,
                },
            )));
            let netif = EspNetif::new_with_conf(&conf)?;
            EspEth::wrap_all(driver, netif)?
        };

        let mut eth = eth;
        eth.start()?;
        log::info!(
            "network: Ethernet up ({})",
            if net.dhcp { "DHCP" } else { "static" }
        );
        Ok(Self { eth })
    }

    pub fn is_connected(&self) -> bool {
        self.eth.is_connected().unwrap_or(false)
    }

    /// Current IPv4 address, if the interface has one.
    pub fn ip(&self) -> Option<[u8; 4]> {
        self.eth
            .netif()
            .get_ip_info()
            .ok()
            .map(|info| info.ip.octets())
    }
}

/// Count the leading 1 bits of a netmask (255.255.255.0 -> 24).
fn mask_to_prefix(mask: [u8; 4]) -> u8 {
    let mut n = 0u8;
    for b in mask {
        n += b.count_ones() as u8;
    }
    n
}
