//! View + worker-thread message types (Phase 2.2 split from
//! `main.rs`) — moved verbatim; re-exported from the crate root
//! so `crate::View` / `crate::Msg` paths keep working.

use crate::daemon::DaemonState;
use crate::sample::Sample;
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    WarpCore,
    Energy,
    Devices,
    Controls,
    Alerts,
    Settings,
}

impl View {
    pub(crate) fn label(self) -> &'static str {
        match self {
            View::WarpCore => "Power Flow",
            View::Energy => "Energy",
            View::Devices => "Devices",
            View::Controls => "Controls",
            View::Alerts => "Alerts",
            View::Settings => "Settings",
        }
    }
}

pub(crate) enum Msg {
    Sample(Sample, Value),
    Auth(bool),
    Daemon(DaemonState),
    FirstRun(crate::first_run::SetupPoll, crate::first_run::TsPoll),
    /// Voice-bar answer from a worker thread (see chat.rs): the
    /// transcript (spoken words, or the typed question), the reply
    /// text, and an error string when the turn failed instead of
    /// answering.
    Voice {
        transcript: String,
        reply: String,
        error: Option<String>,
    },
    /// Pi wake-word listener state from a worker thread that polled
    /// `GET /api/v1/voice/status`: `Some(true)` = listening for
    /// "hey Jarvis", `Some(false)` = listener off, `None` =
    /// unreachable / not signed in.
    VoiceStatus(Option<bool>),
    /// Background fetch result (Phase 1.4): every render-frame HTTP
    /// call moved to a worker thread; the frame only spawns + reads.
    Fetched(FetchKind, FetchResult),
}

/// Which background fetch a `Msg::Fetched` answers. Also the
/// in-flight dedup key: a kind already pending is never respawned.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum FetchKind {
    SettingsReload,
    SettingsQuiet,
    Alerts,
    ControlState,
    HistoryBundle,
    SysProfiles,
    EvStatus,
    OffgridStatus,
    ProfilesBundle,
}

pub(crate) enum FetchResult {
    Settings(Option<Value>, Option<Value>, Option<Value>),
    Alerts(Result<Value, String>),
    Control(Option<Value>, Option<Value>),
    History(Option<Value>, Option<Value>, Option<Value>),
    SysProfiles(Option<Value>, Option<Value>),
    Ev(Option<Value>),
    Offgrid(Option<Value>),
    Profiles(Option<Value>, Option<Value>),
}
