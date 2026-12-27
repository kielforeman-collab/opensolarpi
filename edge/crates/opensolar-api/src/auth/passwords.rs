#[allow(unused_imports)]
use super::*;

/// Bounded insert into the whois verdict cache: expired entries are
/// pruned, and at `WHOIS_CACHE_MAX` the oldest verdict is evicted
/// (Phase 0.1, audit 1.9 — the cache previously only ever grew).
pub(super) fn whois_cache_insert(
    cache: &mut HashMap<IpAddr, (Instant, bool)>,
    ip: IpAddr,
    verdict: bool,
    now: Instant,
) {
    cache.retain(|_, (at, _)| now.duration_since(*at) < WHOIS_CACHE_TTL);
    while cache.len() >= WHOIS_CACHE_MAX && !cache.contains_key(&ip) {
        let oldest = cache.iter().min_by_key(|(_, (at, _))| *at).map(|(k, _)| *k);
        match oldest {
            Some(k) => {
                cache.remove(&k);
            }
            None => break,
        }
    }
    cache.insert(ip, (now, verdict));
}
/// Bounded insert into the in-flight Google OAuth flow map: expired
/// flows are pruned and, at `GOOGLE_PENDING_MAX`, new flows are
/// refused (returns false) instead of growing memory (audit 1.9).
pub(super) fn google_pending_insert(
    pending: &mut HashMap<String, (String, String, String, i64)>,
    state: String,
    entry: (String, String, String, i64),
    now_ts: i64,
) -> bool {
    pending.retain(|_, (_, _, _, exp)| *exp > now_ts);
    if pending.len() >= GOOGLE_PENDING_MAX && !pending.contains_key(&state) {
        return false;
    }
    pending.insert(state, entry);
    true
}
pub(super) fn load_or_create_secret_file(
    path: &Path,
    env_override: Option<&str>,
    prefix: &str,
) -> Result<String> {
    if let Some(val) = env_override {
        let trimmed = val.trim();
        if trimmed.len() >= 16 {
            write_secret_file_0600(path, trimmed)?;
            return Ok(trimmed.to_string());
        } else if !trimmed.is_empty() {
            return Err(anyhow!(
                "Configured secret for {} must be at least 16 characters",
                path.display()
            ));
        }
    }
    if path.exists() {
        let existing = std::fs::read_to_string(path)
            .with_context(|| format!("Failed reading secret {}", path.display()))?;
        let trimmed = existing.trim();
        if trimmed.len() >= 16 {
            return Ok(trimmed.to_string());
        }
    }
    let secret = generate_secret(prefix);
    write_secret_file_0600(path, &secret)?;
    Ok(secret)
}
pub(super) fn generate_secret(prefix: &str) -> String {
    let mut raw = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut raw);
    let hex: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    format!("{prefix}{hex}")
}
/// Write a secret file with mode 0600 FROM CREATION (audit 1.10):
/// `OpenOptionsExt::mode(0o600)` on create, and for a pre-existing
/// looser file, tighten via the open handle BEFORE any secret bytes
/// are written — no 0644 window, no TOCTOU chmod-after-write race.
pub(super) fn write_secret_file_0600(path: &Path, content: &str) -> Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(path)
        .with_context(|| format!("Failed writing secret {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))
            .with_context(|| format!("Failed chmod 0600 {}", path.display()))?;
    }
    file.write_all(format!("{content}\n").as_bytes())
        .with_context(|| format!("Failed writing secret {}", path.display()))?;
    Ok(())
}
pub(super) fn hash_password(password: &str) -> Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| anyhow!("Argon2 password hashing failed: {e}"))?;
    Ok(hash.to_string())
}
pub(super) fn verify_password(password: &str, phc: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(phc) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}
/// Phase 1.2 (audit 2.1): Argon2id is ~80-250 ms CPU + ~19 MiB per
/// operation on a Pi. It must never run on an async worker, and a
/// login burst must not allocate unbounded KDF memory: at most 2
/// concurrent KDFs process-wide, the rest queue on the semaphore
/// (rate limiting still applies before this point).
pub(super) fn argon2_semaphore() -> &'static tokio::sync::Semaphore {
    static SEM: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    SEM.get_or_init(|| tokio::sync::Semaphore::new(2))
}
/// Test/observability hook: KDF permits currently available.
#[cfg(test)]
pub(crate) fn argon2_permits_available() -> usize {
    argon2_semaphore().available_permits()
}
/// KDF concurrency observability (login-burst test + diagnostics):
/// current and peak concurrent Argon2 operations.
pub(super) static ARGON2_CURRENT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
pub(super) static ARGON2_PEAK: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
pub(crate) fn argon2_peak_concurrency() -> usize {
    ARGON2_PEAK.load(std::sync::atomic::Ordering::SeqCst)
}
pub(super) struct Argon2RunGuard;
impl Argon2RunGuard {
    pub(super) fn new() -> Self {
        use std::sync::atomic::Ordering;
        let cur = ARGON2_CURRENT.fetch_add(1, Ordering::SeqCst) + 1;
        ARGON2_PEAK.fetch_max(cur, Ordering::SeqCst);
        Self
    }
}
impl Drop for Argon2RunGuard {
    fn drop(&mut self) {
        ARGON2_CURRENT.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}
pub(super) async fn hash_password_async(password: String) -> Result<String> {
    let _permit = argon2_semaphore()
        .acquire()
        .await
        .map_err(|_| anyhow!("Argon2 semaphore closed"))?;
    tokio::task::spawn_blocking(move || {
        let _run = Argon2RunGuard::new();
        hash_password(&password)
    })
    .await
    .map_err(|e| anyhow!("Argon2 hashing task failed: {e}"))?
}
pub(super) async fn verify_password_async(password: String, phc: String) -> bool {
    let Ok(_permit) = argon2_semaphore().acquire().await else {
        return false;
    };
    tokio::task::spawn_blocking(move || {
        let _run = Argon2RunGuard::new();
        verify_password(&password, &phc)
    })
    .await
    .unwrap_or(false)
}
