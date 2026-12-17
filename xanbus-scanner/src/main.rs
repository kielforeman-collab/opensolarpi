//! CLI: capture / decode / catalogue. Listen-only always; no transmit.

use std::fs::File;
use std::io::{self, BufRead, Write};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use xanbus_scanner::catalogue::CATALOGUE;
use xanbus_scanner::decode::decode;
use xanbus_scanner::frame::Frame;
use xanbus_scanner::logfmt::{format_event, format_frame};
use xanbus_scanner::narrow::{decode_message, Reassembler};
use xanbus_scanner::source::{CaptureSource, ReplaySource};

const USAGE: &str = "\
xanbus-scanner — listen-only Xanbus capture/decode (no transmit path)

USAGE:
  xanbus-scanner capture --source <socketcan:can0|slcan:/dev/ttyACM0> --out <log>
                         [--seconds N] [--guided]
  xanbus-scanner decode <log>
  xanbus-scanner catalogue

capture   Record timestamped frames in candump -L format.
          --guided: type a note + Enter whenever you change ONE setting;
          it is interleaved into the log as an event marker.
decode    Replay a log and print decoded frames + event markers.
catalogue Print the known PGN catalogue and what is still unknown.

Before SocketCAN capture, set the interface listen-only:
  ip link set can0 up type can bitrate 250000 listen-only on
WARNING: Xanbus RJ45 carries 15 V network power on pins 1/2/7.
Connect CAN_L/CAN_H only (pins 4/5). See README.md.";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("capture") => cmd_capture(&args[1..]),
        Some("decode") => cmd_decode(&args[1..]),
        Some("catalogue") => cmd_catalogue(),
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };
    if let Err(e) = result {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn open_source(spec: &str) -> io::Result<Box<dyn CaptureSource>> {
    if let Some(iface) = spec.strip_prefix("socketcan:") {
        #[cfg(target_os = "linux")]
        {
            eprintln!(
                "reminder: {iface} should be listen-only: \
                 ip link set {iface} up type can bitrate 250000 listen-only on"
            );
            Ok(Box::new(xanbus_scanner::socketcan::SocketCanSource::open(
                iface,
            )?))
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = iface;
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "socketcan is Linux-only",
            ))
        }
    } else if let Some(dev) = spec.strip_prefix("slcan:") {
        #[cfg(target_os = "linux")]
        {
            eprintln!("note: SLCAN adapters may ACK frames; prefer SocketCAN listen-only.");
            Ok(Box::new(xanbus_scanner::slcan::SlcanSource::open(dev)?))
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = dev;
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "slcan source is Linux-only",
            ))
        }
    } else if let Some(path) = spec.strip_prefix("replay:") {
        Ok(Box::new(ReplaySource::open(path)?))
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("unknown source {spec:?} (want socketcan:IFACE, slcan:DEV, or replay:LOG)"),
        ))
    }
}

fn cmd_capture(args: &[String]) -> io::Result<()> {
    let spec = flag_value(args, "--source")
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "capture needs --source"))?;
    let out_path = flag_value(args, "--out")
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "capture needs --out"))?;
    let seconds: Option<u64> = flag_value(args, "--seconds")
        .map(|s| {
            s.parse().map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidInput, "--seconds must be a number")
            })
        })
        .transpose()?;
    let guided = args.iter().any(|a| a == "--guided");

    let mut source = open_source(&spec)?;
    let mut out = File::create(&out_path)?;
    writeln!(out, "# xanbus-scanner capture from {}", source.describe())?;
    writeln!(out, "# listen-only; 250 kbit/s; 29-bit extended IDs")?;
    eprintln!(
        "capturing from {} -> {out_path} (Ctrl-C to stop)",
        source.describe()
    );

    // Guided mode: stdin lines become event markers, timestamped on entry.
    let (tx, rx) = mpsc::channel::<String>();
    if guided {
        eprintln!("guided mode: type a note + Enter each time you change ONE setting");
        std::thread::spawn(move || {
            for line in io::stdin().lock().lines() {
                match line {
                    Ok(l) if !l.trim().is_empty() && tx.send(l.trim().to_string()).is_err() => {
                        break;
                    }
                    _ => {}
                }
            }
        });
    }

    let started = Instant::now();
    let mut count: u64 = 0;
    loop {
        if let Some(limit) = seconds {
            if started.elapsed() >= Duration::from_secs(limit) {
                break;
            }
        }
        while let Ok(note) = rx.try_recv() {
            let ts = Frame::now(0, vec![]).map(|f| f.timestamp_us).unwrap_or(0);
            write!(
                out,
                "{}",
                format_event(ts, &format!("setting changed: {note}"))
            )?;
            out.flush()?;
            eprintln!("event marked: {note}");
        }
        match source.next_frame()? {
            Some(frame) => {
                write!(out, "{}", format_frame(&frame, "xanbus0"))?;
                count += 1;
                if count.is_multiple_of(100) {
                    out.flush()?;
                    eprintln!("{count} frames");
                }
            }
            None => break,
        }
    }
    out.flush()?;
    eprintln!("done: {count} frames -> {out_path}");
    Ok(())
}

fn cmd_decode(args: &[String]) -> io::Result<()> {
    let path = args
        .first()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "decode needs a log path"))?;
    let mut source = ReplaySource::open(path)?;
    let mut count: u64 = 0;
    // Fast-packet PGNs reassemble across frames; narrow field decode
    // is UNVERIFIED (see src/narrow.rs). Listen-only: replay only.
    let mut reassembler = Reassembler::new();
    while let Some(frame) = source.next_frame()? {
        for (ts, text) in source.take_events() {
            println!("[{}.{:06}] EVENT {text}", ts / 1_000_000, ts % 1_000_000);
        }
        let narrow = reassembler.push(&frame).and_then(|m| decode_message(&m));
        match narrow {
            Some(n) => println!(
                "[{}.{:06}] id={:08X} {}",
                frame.timestamp_us / 1_000_000,
                frame.timestamp_us % 1_000_000,
                frame.id,
                n
            ),
            None => println!(
                "[{}.{:06}] id={:08X} {}",
                frame.timestamp_us / 1_000_000,
                frame.timestamp_us % 1_000_000,
                frame.id,
                decode(&frame)
            ),
        }
        count += 1;
    }
    for (ts, text) in source.take_events() {
        println!("[{}.{:06}] EVENT {text}", ts / 1_000_000, ts % 1_000_000);
    }
    eprintln!("{count} frames decoded");
    Ok(())
}

fn cmd_catalogue() -> io::Result<()> {
    let mut out = io::stdout().lock();
    for def in CATALOGUE {
        writeln!(out, "{:#08x}  {}", def.pgn, def.name)?;
        writeln!(
            out,
            "          fields: {}",
            def.fields
                .iter()
                .map(|f| f.name)
                .collect::<Vec<_>>()
                .join(", ")
        )?;
        writeln!(out, "          layout: {}", def.layout_note)?;
    }
    writeln!(
        out,
        "\n{} PGNs. Only the J1939 NAME layout (0xEE00) is established;",
        CATALOGUE.len()
    )?;
    writeln!(
        out,
        "all other bit offsets are unknown until live capture proves them."
    )?;
    Ok(())
}
