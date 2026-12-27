//! xanbus-emu CLI. Offline SCP bench ONLY (plan Session G).
//!
//! Hard gates: `--offline-bench-only` is mandatory; `--dry-run` never
//! opens a socket and only prints frames that would be sent; real TX
//! needs `--interface` and passes a 3 s pre-TX guard that aborts on
//! any non-SCP device. Identity/status values are UNVERIFIED
//! placeholders until Session A/B captures land.

use std::io::{self, BufRead, Write};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use xanbus_emu::{Emulator, Guard, Identity, OpState};
use xanbus_scanner::frame::Frame;

const USAGE: &str = "\
xanbus-emu — OFFLINE BENCH ONLY Xanbus device emulator (UNVERIFIED)

USAGE:
  xanbus-emu --offline-bench-only --dry-run
  xanbus-emu --offline-bench-only --interface can0 [--sa 0x80]
             [--name \"XW MPPT60\"] [--fga 865-1030-01] [--serial EMU0000000]
             [--ack-writes] [--seconds N]

Bench only: SCP + adapter + 15.0 V/350 mA bench PSU, ~60 ohm
termination, ZERO real inverter/MPPT connected (plan §12 Mode 2).
Never run on a production bus. Keys during run: s=Standby o=Operating q=quit.";

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn parse_sa(s: &str) -> io::Result<u8> {
    let v = if let Some(hex) = s.strip_prefix("0x") {
        u8::from_str_radix(hex, 16)
    } else {
        s.parse()
    };
    v.map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, format!("bad --sa {s:?}")))
}

fn print_frame(tag: &str, f: &Frame) {
    println!("{tag} id={:08X} {}", f.id, f.data_hex());
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.iter().any(|a| a == "--offline-bench-only") {
        eprintln!("{USAGE}\nerror: --offline-bench-only is mandatory");
        std::process::exit(2);
    }
    let mut identity = Identity::default();
    if let Some(sa) = flag_value(&args, "--sa") {
        match parse_sa(&sa) {
            Ok(v) => identity.source_address = v,
            Err(e) => {
                eprintln!("error: {e}");
                std::process::exit(2);
            }
        }
    }
    if let Some(v) = flag_value(&args, "--name") {
        identity.device_name = v;
    }
    if let Some(v) = flag_value(&args, "--fga") {
        identity.fga = v;
    }
    if let Some(v) = flag_value(&args, "--serial") {
        identity.serial = v;
    }
    let mut emu = Emulator::new(identity);
    emu.ack_writes = args.iter().any(|a| a == "--ack-writes");

    if args.iter().any(|a| a == "--dry-run") {
        println!("dry-run: no socket opened, nothing transmitted (UNVERIFIED placeholders)");
        for f in emu.identity_frames() {
            print_frame("would-tx identity", &f);
        }
        for f in emu.status_frames() {
            print_frame("would-tx status  ", &f);
        }
        return;
    }

    let Some(iface) = flag_value(&args, "--interface") else {
        eprintln!("{USAGE}\nerror: need --dry-run or --interface");
        std::process::exit(2);
    };
    let seconds: Option<u64> = flag_value(&args, "--seconds").and_then(|s| s.parse().ok());
    if let Err(e) = run_bench(&iface, &mut emu, seconds) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
    eprintln!("ISO-requested PGNs: {:x?}", emu.requested_pgns);
    eprintln!(
        "config RAM PGNs: {:x?}",
        emu.config_ram.keys().collect::<Vec<_>>()
    );
}

#[cfg(not(target_os = "linux"))]
fn run_bench(_iface: &str, _emu: &mut Emulator, _seconds: Option<u64>) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "SocketCAN is Linux-only; use --dry-run",
    ))
}

#[cfg(target_os = "linux")]
fn run_bench(iface: &str, emu: &mut Emulator, seconds: Option<u64>) -> io::Result<()> {
    let mut bus = linux::Bus::open(iface)?;
    // 3 s pre-TX guard: listen only, abort on non-SCP traffic.
    eprintln!("guard: listening 3 s before any TX on {iface} (offline bench only)…");
    let mut guard = Guard::new();
    let guard_end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < guard_end {
        if let Some(f) = bus.poll(Duration::from_millis(100))? {
            guard
                .observe(&f)
                .map_err(|e| io::Error::new(io::ErrorKind::PermissionDenied, e))?;
        }
    }
    eprintln!(
        "guard passed: {} frames, scp_seen={}",
        guard.frames_seen, guard.scp_seen
    );

    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            match line {
                Ok(l) if tx.send(l.trim().to_string()).is_err() => break,
                _ => {}
            }
        }
    });

    for f in emu.identity_frames() {
        bus.send(&f)?;
    }
    let started = Instant::now();
    let mut last_status = Instant::now() - Duration::from_secs(1);
    loop {
        if let Some(limit) = seconds {
            if started.elapsed() >= Duration::from_secs(limit) {
                break;
            }
        }
        while let Ok(cmd) = rx.try_recv() {
            match cmd.as_str() {
                "s" => {
                    emu.op_state = OpState::Standby;
                    eprintln!("op_state=Standby");
                }
                "o" => {
                    emu.op_state = OpState::Operating;
                    eprintln!("op_state=Operating");
                }
                "q" => return Ok(()),
                _ => eprintln!("keys: s=Standby o=Operating q=quit"),
            }
        }
        if last_status.elapsed() >= Duration::from_secs(1) {
            for f in emu.status_frames() {
                bus.send(&f)?;
            }
            last_status = Instant::now();
        }
        if let Some(f) = bus.poll(Duration::from_millis(50))? {
            let before = emu.requested_pgns.len();
            for reply in emu.handle(&f) {
                bus.send(&reply)?;
            }
            if emu.requested_pgns.len() > before {
                eprintln!("ISO request: {:#x}", emu.requested_pgns[before]);
                io::stderr().flush().ok();
            }
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::CString;
    use std::io;
    use std::os::unix::io::RawFd;
    use std::time::Duration;
    use xanbus_scanner::frame::Frame;

    const PF_CAN: libc::c_int = 29;
    const CAN_RAW: libc::c_int = 1;
    const CAN_EFF_FLAG: u32 = 0x8000_0000;
    const CAN_ERR_FLAG: u32 = 0x2000_0000;
    const CAN_RTR_FLAG: u32 = 0x4000_0000;

    #[repr(C)]
    #[derive(Default)]
    struct CanFrame {
        can_id: u32,
        len: u8,
        pad: u8,
        res0: u8,
        len8_dlc: u8,
        data: [u8; 8],
    }

    #[repr(C)]
    struct SockaddrCan {
        can_family: libc::sa_family_t,
        can_ifindex: libc::c_int,
        rx_id: u32,
        tx_id: u32,
    }

    pub struct Bus {
        fd: RawFd,
    }

    impl Bus {
        pub fn open(iface: &str) -> io::Result<Self> {
            let cname = CString::new(iface)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "bad interface name"))?;
            // SAFETY: plain libc calls, checked returns, fd owned by self.
            unsafe {
                let ifindex = libc::if_nametoindex(cname.as_ptr());
                if ifindex == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        format!("interface {iface} not found"),
                    ));
                }
                let fd = libc::socket(PF_CAN, libc::SOCK_RAW, CAN_RAW);
                if fd < 0 {
                    return Err(io::Error::last_os_error());
                }
                let addr = SockaddrCan {
                    can_family: PF_CAN as libc::sa_family_t,
                    can_ifindex: ifindex as libc::c_int,
                    rx_id: 0,
                    tx_id: 0,
                };
                if libc::bind(
                    fd,
                    &addr as *const SockaddrCan as *const libc::sockaddr,
                    std::mem::size_of::<SockaddrCan>() as libc::socklen_t,
                ) < 0
                {
                    let e = io::Error::last_os_error();
                    libc::close(fd);
                    return Err(e);
                }
                // Receive our own TX so handle() can ignore it by SA and
                // a parallel scanner log stays the unified record.
                let on: libc::c_int = 1;
                libc::setsockopt(fd, 101, 4, &on as *const _ as *const libc::c_void, 4);
                Ok(Self { fd })
            }
        }

        pub fn poll(&mut self, timeout: Duration) -> io::Result<Option<Frame>> {
            let mut pfd = libc::pollfd {
                fd: self.fd,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: pfd valid for the call.
            let rc = unsafe {
                libc::poll(
                    &mut pfd,
                    1,
                    timeout.as_millis().min(i32::MAX as u128) as i32,
                )
            };
            if rc <= 0 {
                return Ok(None);
            }
            let mut raw = CanFrame::default();
            // SAFETY: raw is a valid can_frame buffer.
            let n = unsafe {
                libc::read(
                    self.fd,
                    &mut raw as *mut CanFrame as *mut libc::c_void,
                    std::mem::size_of::<CanFrame>(),
                )
            };
            if n < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    return Ok(None);
                }
                return Err(e);
            }
            if (n as usize) < std::mem::size_of::<CanFrame>()
                || raw.can_id & (CAN_ERR_FLAG | CAN_RTR_FLAG) != 0
                || raw.can_id & CAN_EFF_FLAG == 0
            {
                return Ok(None);
            }
            let len = (raw.len as usize).min(8);
            Frame::now(raw.can_id & 0x1FFF_FFFF, raw.data[..len].to_vec())
                .map(Some)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))
        }

        pub fn send(&mut self, frame: &Frame) -> io::Result<()> {
            let mut raw = CanFrame {
                can_id: frame.id | CAN_EFF_FLAG,
                len: frame.data.len() as u8,
                ..CanFrame::default()
            };
            raw.data[..frame.data.len()].copy_from_slice(&frame.data);
            // SAFETY: raw valid can_frame; fd is the bound CAN socket.
            let n = unsafe {
                libc::write(
                    self.fd,
                    &raw as *const CanFrame as *const libc::c_void,
                    std::mem::size_of::<CanFrame>(),
                )
            };
            if n < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            // SAFETY: fd from socket(), closed once.
            unsafe { libc::close(self.fd) };
        }
    }
}
