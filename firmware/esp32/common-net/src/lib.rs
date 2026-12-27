//! Shared polling plumbing for the ESP32 panels.
//!
//! Phase 2.3 (audit §2.7): the AGC and CrowPanel variants used to poll
//! Modbus synchronously on the touch/UI loop, so a dead bus froze
//! touch for its full 500 ms timeout (and the boot scan froze it far
//! longer). Polling now runs on a dedicated thread — the shape the
//! Slint variant already had — and publishes through the
//! double-buffered snapshot channel in this crate:
//!
//! - The poll thread owns the gateway + transport. It writes each new
//!   [`GatewaySnapshot`] into the inactive slot, then flips the active
//!   index. It never waits on the UI.
//! - The UI loop reads the active slot only when the generation moved
//!   ([`SnapshotBuffer::take_new`]), so a poll in flight can never
//!   stall a tap, and the UI never sees a half-written view.
//! - Brand-picker changes travel the other way as a
//!   [`PollRequest`]: the UI posts the new selection with a bumped
//!   request generation, the poll thread applies it (reselect, baud
//!   switch, re-scan) and tags every snapshot it publishes with the
//!   generation it has applied. The UI ignores snapshots from before
//!   its latest request, so a stale snapshot can never revert the
//!   picker or resurrect old-brand readings as live.
//!
//! What stays in the variant crates: the transport (two UARTs on the
//! P4, one shared bus on the S3), its baud switching, and the scan
//! target — those differ by hardware. The MQTT/OTA/Wi-Fi/Ethernet
//! threads already live in `common`; this crate is only the poll
//! channel, so it stays host-testable with no ESP-IDF dependency.

// AtomicU32, not U64: neither ESP32 target (riscv32 P4, xtensa S3)
// has 64-bit atomics. Counts/generations wrap after 4 billion
// publishes/requests — at 10 Hz that is 13 years of uptime.
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use open_solar_esp32_common::gateway::GatewayView;
use open_solar_esp32_common::selection::BrandSelection;

/// One published gateway view, tagged with the brand-request
/// generation it was decoded under.
#[derive(Clone)]
pub struct GatewaySnapshot {
    /// Request generation the poll thread had applied when this
    /// snapshot was published (0 = the boot selection).
    pub generation: u32,
    /// Brands the view was decoded under (inverter, battery).
    pub inverter_brand: &'static str,
    pub battery_brand: &'static str,
    /// True when the poll that produced this snapshot answered.
    /// The UI marks the screen dirty on a successful poll, exactly
    /// as the old in-loop poll did.
    pub polled_ok: bool,
    pub view: GatewayView,
}

/// Double-buffered snapshot channel: two slots, one active index,
/// one publish counter. Single publisher (the poll thread), single
/// reader (the UI loop) — the panel shape; the mutexes only guard
/// the slot swap, never a bus transaction.
pub struct SnapshotBuffer<T> {
    slots: [Mutex<Option<T>>; 2],
    active: AtomicUsize,
    published: AtomicU32,
}

impl<T> Default for SnapshotBuffer<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> SnapshotBuffer<T> {
    pub fn new() -> Self {
        Self {
            slots: [Mutex::new(None), Mutex::new(None)],
            active: AtomicUsize::new(0),
            published: AtomicU32::new(0),
        }
    }

    /// Publish into the inactive slot, then flip. A reader holding
    /// the previously active slot is never disturbed mid-read: it
    /// clones out under that slot's lock, and this writes the other.
    pub fn publish(&self, value: T) {
        let next = 1 - self.active.load(Ordering::Acquire);
        *self.slots[next].lock().unwrap() = Some(value);
        self.active.store(next, Ordering::Release);
        self.published.fetch_add(1, Ordering::Release);
    }

    /// How many snapshots have been published (monotonic).
    pub fn published_count(&self) -> u32 {
        self.published.load(Ordering::Acquire)
    }
}

impl<T: Clone> SnapshotBuffer<T> {
    /// Clone the newest snapshot if one was published since
    /// `seen` (the count from the last call). Returns the snapshot
    /// and the new count to pass next time. `None` when nothing new
    /// landed — the common case on a 20 ms UI loop vs a 100 ms poll.
    pub fn take_new(&self, seen: u32) -> Option<(T, u32)> {
        let count = self.published_count();
        if count == seen {
            return None;
        }
        let active = self.active.load(Ordering::Acquire);
        let value = self.slots[active].lock().unwrap().clone()?;
        Some((value, count))
    }
}

/// The UI -> poll-thread brand request. The UI posts on every picker
/// change; the poll thread reads the latest and applies it when the
/// generation moves.
#[derive(Clone, Copy)]
pub struct PollRequest {
    pub generation: u32,
    pub selection: BrandSelection,
}

/// Shared poll channel handed to both threads.
pub struct PollChannel {
    pub snapshots: SnapshotBuffer<GatewaySnapshot>,
    request: Mutex<PollRequest>,
}

impl PollChannel {
    pub fn new(selection: BrandSelection) -> Arc<Self> {
        Arc::new(Self {
            snapshots: SnapshotBuffer::new(),
            request: Mutex::new(PollRequest {
                generation: 0,
                selection,
            }),
        })
    }

    /// UI side: post a brand change. Returns the new generation;
    /// snapshots tagged below it are stale and must be ignored.
    pub fn request(&self, selection: BrandSelection) -> u32 {
        let mut req = self.request.lock().unwrap();
        req.generation = req.generation.wrapping_add(1);
        req.selection = selection;
        req.generation
    }

    /// Poll-thread side: the latest request.
    pub fn latest_request(&self) -> PollRequest {
        *self.request.lock().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(generation: u32, soc: f32) -> GatewaySnapshot {
        GatewaySnapshot {
            generation,
            inverter_brand: "ruixu",
            battery_brand: "ruixu",
            polled_ok: true,
            view: GatewayView {
                battery_soc: Some(soc),
                ..GatewayView::default()
            },
        }
    }

    #[test]
    fn take_new_only_returns_each_publish_once() {
        let buf = SnapshotBuffer::new();
        assert!(buf.take_new(0).is_none());
        buf.publish(snapshot(0, 50.0));
        let (snap, seen) = buf.take_new(0).expect("first publish");
        assert_eq!(snap.view.battery_soc, Some(50.0));
        assert!(buf.take_new(seen).is_none());
        buf.publish(snapshot(0, 51.0));
        buf.publish(snapshot(0, 52.0));
        // Two publishes between reads: the reader gets the newest.
        let (snap, seen) = buf.take_new(seen).expect("newest publish");
        assert_eq!(snap.view.battery_soc, Some(52.0));
        assert_eq!(seen, 3);
    }

    #[test]
    fn request_generations_increase_and_snapshot_tags_follow() {
        let channel = PollChannel::new(BrandSelection::default());
        assert_eq!(channel.latest_request().generation, 0);
        let gen = channel.request(BrandSelection::default());
        assert_eq!(gen, 1);
        assert_eq!(channel.latest_request().generation, 1);
        // A snapshot published under the old generation is stale
        // against the new request — the UI-side guard compares
        // exactly these two numbers.
        channel.snapshots.publish(snapshot(0, 50.0));
        let (snap, _) = channel.snapshots.take_new(0).unwrap();
        assert!(snap.generation < channel.latest_request().generation);
    }
}
